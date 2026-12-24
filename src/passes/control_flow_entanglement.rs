// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/control_flow_entanglement.rs

//! 控制流纠缠：将函数内的无条件 `br`、条件分支、`switch` 目标与 `invoke`
//! 正常后继改写为不透明谓词守卫的边，假边指向同函数真实块或克隆假块子图；
//! 无条件边命中 `twin_pct` 时改写为运行期可变、两侧均通向真实后继的语义
//! 双胞胎分支（无需谓词桩）。基础设施位于 [`crate::utils::ir_utils::entangle`]；
//! 与 `basic_block_split` 组合时按 `-C passes=bbs,cfe` 顺序运行；配置见
//! `[control_flow_entanglement]` 与 `docs/passes/control_flow_entanglement.md`。

use std::cell::{Cell, RefCell};

use lib_unknown::rand::core::{random, random_range};
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue, InstructionValue};
use llvm_pass::llvm_sys::LLVMOpcode;
use llvm_pass::llvm_sys::core::{
    LLVMGetCalledValue, LLVMGetInstructionOpcode, LLVMGetValueName2, LLVMSetSuccessor,
};
use llvm_pass::{InstructionExt, ModulePass, ModuleRef, PreservedAnalyses};

use crate::utils::conf::CONFIG;
use crate::utils::conf::control_flow_entanglement::{
    BOGUS_MAX_BLOCKS, ControlFlowEntanglementConfig,
};
use crate::utils::conf::target_func::{FuncSymbol, PassRule, TargetDecision};
use crate::utils::ir_utils::{
    BOGUS_BLOCK_PREFIX, FuncletCache, GuardContext, block_has_token, build_clone_pool,
    build_twin_pool, create_scratch_global, create_state_global, create_trampoline,
    function_has_enum_attribute, insert_opaque_guarded_edge, insert_runtime_twin_edge,
    is_blocking_terminator, is_generated_bogus_block, is_landing_pad_block, link_predicates,
    pool_needs_scratch, replace_phi_predecessor, strip_memory_effect_attributes,
};
use crate::*;

pub const PASS_NAME: &str = "ControlFlowEntanglement";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "control_flow_entanglement";

/// 不依赖配置的函数级跳过判定。
fn should_skip_function<'ctx>(tag: &str, func: FunctionValue<'ctx>, func_name: &str) -> bool {
    if func.as_global_value().is_declaration() {
        pdebug!(tag, "函数 {} 跳过: 只有声明, 没有函数体", func_name);
        return true;
    }
    // 展开器在异常路径直接调用 personality；注入调用可能破坏展开期行为。
    if func_name == "rust_eh_personality" {
        pdebug!(tag, "函数 {} 跳过: EH personality 例程不可纠缠", func_name);
        return true;
    }
    if function_has_enum_attribute(func, "naked")
        || function_has_enum_attribute(func, "returns_twice")
    {
        pdebug!(tag, "函数 {} 跳过: 含 naked/returns_twice 属性", func_name);
        return true;
    }
    if func.count_basic_blocks() == 0 {
        pdebug!(tag, "函数 {} 跳过: 没有任何基本块", func_name);
        return true;
    }
    // 协程的挂起 / 恢复边由 coro 状态机专用 intrinsic 维护，注入守卫会破坏其
    // 前后置条件，仍整函数跳过；WinEH funclet 则按块处理（见 collect_sites）。
    if function_has_enum_attribute(func, "presplitcoroutine")
        || func
            .get_basic_blocks()
            .iter()
            .any(|bb| bb.get_instructions().any(is_coro_intrinsic_call))
    {
        pdebug!(tag, "函数 {} 跳过: 协程函数", func_name);
        return true;
    }

    false
}

/// 是否为协程相关 intrinsic 调用（`llvm.coro.*`）。
fn is_coro_intrinsic_call(inst: InstructionValue<'_>) -> bool {
    let raw = inst.as_value_ref();
    // SAFETY: inst 是存活指令；被调名称字节仅在调用期间借用。
    unsafe {
        if LLVMGetInstructionOpcode(raw) != LLVMOpcode::LLVMCall {
            return false;
        }
        let called = LLVMGetCalledValue(raw);
        if called.is_null() {
            return false;
        }
        let mut name_len = 0usize;
        let name_ptr = LLVMGetValueName2(called, &mut name_len);
        if name_ptr.is_null() || name_len == 0 {
            return false;
        }
        let name = std::slice::from_raw_parts(name_ptr as *const u8, name_len);
        name.starts_with(b"llvm.coro.")
    }
}

/// EH pad 入口块（`catchpad` / `cleanuppad` / `catchswitch`）：pad 必须是块首且
/// 是 funclet 入口，保持不作为边源；funclet 区域内的普通块仍可纠缠。
fn block_is_eh_pad_entry(bb: BasicBlock<'_>) -> bool {
    bb.get_instructions().any(|inst| {
        // SAFETY: inst 是块内存活指令。
        matches!(
            unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) },
            LLVMOpcode::LLVMCatchPad | LLVMOpcode::LLVMCleanupPad | LLVMOpcode::LLVMCatchSwitch
        )
    })
}

/// 按有效配置检查函数块数是否超过 `skip_total_blocks` 安全阈值。
fn exceeds_skip_total_blocks<'ctx>(
    tag: &str,
    func: FunctionValue<'ctx>,
    func_name: &str,
    skip_total_blocks: usize,
) -> bool {
    if skip_total_blocks == 0 {
        return false;
    }
    let block_count = func.count_basic_blocks() as usize;
    if block_count > skip_total_blocks {
        pdebug!(
            tag,
            "函数 {} 跳过: 块数 {} 超过上限 {}",
            func_name,
            block_count,
            skip_total_blocks
        );
        return true;
    }

    false
}

fn is_unconditional_branch(term: InstructionValue<'_>) -> bool {
    if term.num_successors() != 1 {
        return false;
    }
    // SAFETY: term 是存活终结指令。
    let opcode = unsafe { LLVMGetInstructionOpcode(term.as_value_ref()) };
    // LLVM 21/22 用 LLVMBr(2) 表示 br，LLVM 23 拆分为 LLVMUncondBr/LLVMCondBr；
    // 这里不直接依赖版本相关枚举，排除其他可能只有一个后继的终结符即可。
    !is_blocking_terminator(opcode) && opcode != LLVMOpcode::LLVMSwitch
}

fn target_eligible_for_trampoline(bb: BasicBlock<'_>) -> bool {
    !is_generated_bogus_block(bb) && !is_landing_pad_block(bb) && !block_has_token(bb)
}

/// 收集 switch 的各后继及其出现次数（default 与每个 case 各计一次）。
fn switch_successors<'ctx>(term: InstructionValue<'ctx>) -> Vec<(BasicBlock<'ctx>, usize)> {
    let mut out: Vec<(BasicBlock<'ctx>, usize)> = Vec::new();
    for i in 0..term.num_successors() {
        let Some(succ) = term.get_successor(i) else {
            continue;
        };
        if let Some((_, count)) = out
            .iter_mut()
            .find(|(bb, _)| bb.as_mut_ptr() == succ.as_mut_ptr())
        {
            *count += 1;
        } else {
            out.push((succ, 1));
        }
    }
    out
}

fn switch_has_eligible_target(term: InstructionValue<'_>) -> bool {
    switch_successors(term)
        .into_iter()
        .any(|(bb, count)| count == 1 && target_eligible_for_trampoline(bb))
}

/// 单个终结符站点的待改写计划；同一站点的多条边一起处理。
enum EdgeSite<'ctx> {
    Uncond {
        block: BasicBlock<'ctx>,
        next: BasicBlock<'ctx>,
    },
    TwinUncond {
        block: BasicBlock<'ctx>,
        next: BasicBlock<'ctx>,
    },
    Cond {
        block: BasicBlock<'ctx>,
        succs: [BasicBlock<'ctx>; 2],
    },
    Switch {
        block: BasicBlock<'ctx>,
    },
    Invoke {
        block: BasicBlock<'ctx>,
        normal: BasicBlock<'ctx>,
    },
}

/// 站点前的最低预留块数（单目标最坏情况；`switch` 目标数另按剩余预算截断）。
fn site_reserve(site: &EdgeSite<'_>) -> usize {
    match site {
        EdgeSite::Uncond { .. } => BOGUS_MAX_BLOCKS,
        EdgeSite::TwinUncond { .. } => 1,
        EdgeSite::Cond { .. } => 2 + 2 * BOGUS_MAX_BLOCKS,
        EdgeSite::Invoke { .. } => 1 + BOGUS_MAX_BLOCKS,
        EdgeSite::Switch { .. } => 1 + BOGUS_MAX_BLOCKS,
    }
}

fn roll_pct(pct: u8) -> bool {
    pct > 0 && random_range(1..=100u8) <= pct
}

/// 收集函数内可由 CFE 处理的边站点（在修改前快照）。
fn collect_sites<'ctx>(
    func: FunctionValue<'ctx>,
    cfg: &ControlFlowEntanglementConfig,
) -> Vec<EdgeSite<'ctx>> {
    let mut sites = Vec::new();
    if cfg.uncond_pct == 0
        && cfg.twin_pct == 0
        && cfg.cond_br_pct == 0
        && cfg.switch_pct == 0
        && cfg.invoke_pct == 0
    {
        return sites;
    }
    for bb in func.get_basic_blocks() {
        if is_generated_bogus_block(bb) || is_landing_pad_block(bb) || block_is_eh_pad_entry(bb) {
            continue;
        }
        let Some(term) = bb.get_terminator() else {
            continue;
        };
        // SAFETY: term 是存活终结指令。
        let opcode = unsafe { LLVMGetInstructionOpcode(term.as_value_ref()) };
        if opcode == LLVMOpcode::LLVMInvoke {
            if !roll_pct(cfg.invoke_pct) {
                continue;
            }
            let Some(normal) = term.get_successor(0) else {
                continue;
            };
            let Some(unwind) = term.get_successor(1) else {
                continue;
            };
            if normal.as_mut_ptr() == unwind.as_mut_ptr() || !target_eligible_for_trampoline(normal)
            {
                continue;
            }
            sites.push(EdgeSite::Invoke { block: bb, normal });
            continue;
        }
        if opcode == LLVMOpcode::LLVMSwitch {
            if !roll_pct(cfg.switch_pct) {
                continue;
            }
            if switch_has_eligible_target(term) {
                sites.push(EdgeSite::Switch { block: bb });
            }
            continue;
        }
        if is_blocking_terminator(opcode) {
            continue;
        }
        if is_unconditional_branch(term) {
            let Some(succ) = term.get_successor(0) else {
                continue;
            };
            // 自环无条件边不纳入 twin / 普通守卫候选（双胞胎会退化为自循环分支），
            // 避免统计与实际改写不一致。
            if succ.as_mut_ptr() == bb.as_mut_ptr() || !target_eligible_for_trampoline(succ) {
                continue;
            }
            if roll_pct(cfg.twin_pct) {
                sites.push(EdgeSite::TwinUncond {
                    block: bb,
                    next: succ,
                });
            } else if roll_pct(cfg.uncond_pct) {
                sites.push(EdgeSite::Uncond {
                    block: bb,
                    next: succ,
                });
            }
            continue;
        }
        if term.num_successors() == 2 {
            if !roll_pct(cfg.cond_br_pct) {
                continue;
            }
            let Some(s0) = term.get_successor(0) else {
                continue;
            };
            let Some(s1) = term.get_successor(1) else {
                continue;
            };
            if s0.as_mut_ptr() == s1.as_mut_ptr()
                || !target_eligible_for_trampoline(s0)
                || !target_eligible_for_trampoline(s1)
            {
                continue;
            }
            sites.push(EdgeSite::Cond {
                block: bb,
                succs: [s0, s1],
            });
        }
    }
    // 随机打乱处理顺序，避免预算耗尽时只保护布局前部的边。
    for i in (1..sites.len()).rev() {
        let j = random_range(0..=i);
        sites.swap(i, j);
    }
    sites
}

/// 预规划的函数；边站点、克隆池与原始块快照在任何修改前算好。
struct PlannedFunction<'ctx> {
    func: FunctionValue<'ctx>,
    name: String,
    cfg: ControlFlowEntanglementConfig,
    pool: Vec<InstructionValue<'ctx>>,
    twin_pool: Vec<InstructionValue<'ctx>>,
    original_blocks: Vec<BasicBlock<'ctx>>,
    sites: Vec<EdgeSite<'ctx>>,
}

pub struct ControlFlowEntanglementPass;

impl ModulePass for ControlFlowEntanglementPass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.control_flow_entanglement;
        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        let inkwell_module = module.as_inkwell();
        let ctx = inkwell_module.get_context();

        let mut eligible: Vec<PlannedFunction<'_>> = Vec::new();
        for func in inkwell_module.get_functions() {
            let func_name = func.get_name().to_string_lossy().into_owned();
            if should_skip_function(tag, func, &func_name) {
                continue;
            }
            let effective_cfg = match CONFIG
                .target_func
                .decide_symbol(&FuncSymbol::new(&func_name), RULE_NAME)
            {
                TargetDecision::Skip => continue,
                TargetDecision::Explicit { config } => config
                    .and_then(PassRule::as_control_flow_entanglement)
                    .map_or_else(|| cfg.clone(), |rule| rule.resolve(cfg)),
                TargetDecision::Abstain => {
                    if random_range(1..=100u8) > cfg.other_pct {
                        continue;
                    }
                    cfg.clone()
                }
            };
            if exceeds_skip_total_blocks(tag, func, &func_name, effective_cfg.skip_total_blocks) {
                continue;
            }
            let sites = collect_sites(func, &effective_cfg);
            if sites.is_empty() {
                continue;
            }
            let original_blocks: Vec<_> = func
                .get_basic_blocks()
                .into_iter()
                .filter(|bb| !is_generated_bogus_block(*bb))
                .collect();
            let needs_twin_pool = sites
                .iter()
                .any(|site| matches!(site, EdgeSite::TwinUncond { .. }));
            let needs_clone_pool = sites
                .iter()
                .any(|site| !matches!(site, EdgeSite::TwinUncond { .. }));
            let planned = PlannedFunction {
                func,
                name: func_name,
                cfg: effective_cfg,
                pool: if needs_clone_pool {
                    build_clone_pool(func)
                } else {
                    Vec::new()
                },
                twin_pool: if needs_twin_pool {
                    build_twin_pool(func)
                } else {
                    Vec::new()
                },
                original_blocks,
                sites,
            };
            eligible.push(planned);
        }
        if eligible.is_empty() {
            pdebug!(tag, module, "当前模块没有可纠缠的函数。");
            return PreservedAnalyses::All;
        }

        // 仅当存在需要不透明谓词的站点时才链接谓词桩；纯语义双胞胎站点无需谓词桩。
        let needs_predicates = eligible.iter().any(|p| {
            p.sites
                .iter()
                .any(|site| !matches!(site, EdgeSite::TwinUncond { .. }))
        });
        let pred_fns = if needs_predicates {
            match link_predicates(&inkwell_module) {
                Ok(fns) => fns,
                Err(err) => {
                    perror!(tag, module, "生成/链接不透明谓词桩失败: {}", err);
                    // 链接失败可能已对模块产生部分修改，保守声明不保留任何分析。
                    return PreservedAnalyses::None;
                }
            }
        } else {
            Vec::new()
        };

        let builder = ctx.create_builder();
        let suffix = format!("_{:x}", random::<u64>());

        for (func_idx, planned) in eligible.iter().enumerate() {
            let func = planned.func;
            let func_name = &planned.name;
            let planned_cfg = &planned.cfg;
            let state_name = format!("v{:x}_{func_idx}", random::<u64>());
            let ghost_state = create_state_global(&inkwell_module, ctx, &state_name);
            let needs_scratch =
                pool_needs_scratch(&planned.pool) || pool_needs_scratch(&planned.twin_pool);
            let scratch_ptr = needs_scratch.then(|| {
                let scratch_name = format!("w{:x}_{func_idx}", random::<u64>());
                create_scratch_global(&inkwell_module, ctx, &scratch_name)
            });
            let guard = GuardContext {
                ctx,
                builder: &builder,
                cfg: planned_cfg,
                ghost_state,
                scratch_ptr,
                pool: &planned.pool,
                twin_pool: &planned.twin_pool,
                real_targets: &planned.original_blocks,
                pred_fns: &pred_fns,
                simulations_used: Cell::new(0),
                funclet_cache: RefCell::new(FuncletCache::default()),
                dom_cache: RefCell::new(None),
                real_edge_hits: Cell::new(0),
                fallback_clones: Cell::new(0),
                block_gate_skips: Cell::new(0),
                budget_exhausted: Cell::new(false),
            };

            let mut guarded_edges = 0usize;
            let mut added_blocks = 0usize;
            let mut func_modified = false;
            let budget = planned_cfg.max_added_blocks;

            for (site_idx, site) in planned.sites.iter().enumerate() {
                // 站点前按最低预留检查：放不下就跳过该站点，避免半成品改写。
                let remaining = budget.saturating_sub(added_blocks);
                let reserve = site_reserve(site);
                if reserve > remaining {
                    pdebug!(
                        tag,
                        module,
                        "函数 {} 站点 {} 预留 {} 块超过剩余预算 {}，跳过",
                        func_name,
                        site_idx,
                        reserve,
                        remaining
                    );
                    continue;
                }
                match site {
                    EdgeSite::Uncond { block, next } => {
                        let edge_suffix = format!("{suffix}.{site_idx}");
                        if let Some(num_bogus) =
                            insert_opaque_guarded_edge(&guard, func, *block, *next, &edge_suffix)
                        {
                            guarded_edges += 1;
                            added_blocks += num_bogus;
                            func_modified = true;
                        }
                    }
                    EdgeSite::TwinUncond { block, next } => {
                        let edge_suffix = format!("{suffix}.{site_idx}.tw");
                        if insert_runtime_twin_edge(&guard, func, *block, *next, &edge_suffix)
                            .is_some()
                        {
                            guarded_edges += 1;
                            added_blocks += 1;
                            func_modified = true;
                        }
                    }
                    EdgeSite::Cond { block, succs } => {
                        let Some(term) = block.get_terminator() else {
                            continue;
                        };
                        let site_suffix = format!("{suffix}.{site_idx}");
                        let tramp0 = create_trampoline(
                            ctx,
                            &builder,
                            func,
                            succs[0],
                            &format!("{BOGUS_BLOCK_PREFIX}{site_suffix}_t0"),
                        );
                        let tramp1 = create_trampoline(
                            ctx,
                            &builder,
                            func,
                            succs[1],
                            &format!("{BOGUS_BLOCK_PREFIX}{site_suffix}_t1"),
                        );
                        guard
                            .funclet_cache
                            .borrow_mut()
                            .invalidate(func.as_value_ref());
                        let raw = term.as_value_ref();
                        // SAFETY: term 是存活条件分支；索引 0/1 对应其两个后继边。
                        unsafe {
                            LLVMSetSuccessor(raw, 0, tramp0.as_mut_ptr());
                            LLVMSetSuccessor(raw, 1, tramp1.as_mut_ptr());
                        }
                        replace_phi_predecessor(&builder, succs[0], *block, tramp0);
                        replace_phi_predecessor(&builder, succs[1], *block, tramp1);
                        added_blocks += 2;
                        func_modified = true;

                        for (i, (tramp, real_next)) in [(tramp0, succs[0]), (tramp1, succs[1])]
                            .into_iter()
                            .enumerate()
                        {
                            let edge_suffix = format!("{site_suffix}.{i}");
                            if let Some(num_bogus) = insert_opaque_guarded_edge(
                                &guard,
                                func,
                                tramp,
                                real_next,
                                &edge_suffix,
                            ) {
                                guarded_edges += 1;
                                added_blocks += num_bogus;
                            }
                        }
                    }
                    EdgeSite::Invoke { block, normal } => {
                        let Some(term) = block.get_terminator() else {
                            continue;
                        };
                        let site_suffix = format!("{suffix}.{site_idx}");
                        let tramp = create_trampoline(
                            ctx,
                            &builder,
                            func,
                            *normal,
                            &format!("{BOGUS_BLOCK_PREFIX}{site_suffix}_ti"),
                        );
                        guard
                            .funclet_cache
                            .borrow_mut()
                            .invalidate(func.as_value_ref());
                        let raw = term.as_value_ref();
                        // SAFETY: invoke 的后继 0 为正常目标，1 为 unwind 目标；此处仅改写正常边。
                        unsafe {
                            LLVMSetSuccessor(raw, 0, tramp.as_mut_ptr());
                        }
                        replace_phi_predecessor(&builder, *normal, *block, tramp);
                        added_blocks += 1;
                        let edge_suffix = format!("{site_suffix}.i");
                        if let Some(num_bogus) =
                            insert_opaque_guarded_edge(&guard, func, tramp, *normal, &edge_suffix)
                        {
                            guarded_edges += 1;
                            added_blocks += num_bogus;
                            func_modified = true;
                        }
                    }
                    EdgeSite::Switch { block } => {
                        let Some(term) = block.get_terminator() else {
                            continue;
                        };
                        let raw = term.as_value_ref();
                        let succ_count = term.num_successors();
                        let mut candidates: Vec<BasicBlock<'_>> = switch_successors(term)
                            .into_iter()
                            .filter_map(|(bb, count)| {
                                (count == 1 && target_eligible_for_trampoline(bb)).then_some(bb)
                            })
                            .collect();
                        if candidates.is_empty() {
                            continue;
                        }
                        for i in (1..candidates.len()).rev() {
                            let j = random_range(0..=i);
                            candidates.swap(i, j);
                        }
                        // 按剩余预算封顶，超出部分保持直连。
                        candidates.truncate(remaining / (1 + BOGUS_MAX_BLOCKS));
                        if candidates.is_empty() {
                            continue;
                        }
                        let mut selected: Vec<(BasicBlock<'_>, BasicBlock<'_>)> =
                            Vec::with_capacity(candidates.len());
                        for (j, target) in candidates.iter().enumerate() {
                            let tramp = create_trampoline(
                                ctx,
                                &builder,
                                func,
                                *target,
                                &format!("{BOGUS_BLOCK_PREFIX}{suffix}.{site_idx}_sw{j}"),
                            );
                            selected.push((*target, tramp));
                        }
                        guard
                            .funclet_cache
                            .borrow_mut()
                            .invalidate(func.as_value_ref());
                        // 原地改写 switch 后继（index 0 为 default，其余为各 case），
                        // 保留条件、case 值与分支权重元数据；LLVM 21 无
                        // LLVMGetSwitchCaseValue，不能依赖读取 case 值后重建 switch。
                        for i in 0..succ_count {
                            let Some(succ) = term.get_successor(i) else {
                                continue;
                            };
                            let Some(&(_, tramp)) = selected
                                .iter()
                                .find(|(target, _)| target.as_mut_ptr() == succ.as_mut_ptr())
                            else {
                                continue;
                            };
                            // SAFETY: i 在 switch 后继索引范围内，tramp 为存活基本块。
                            unsafe {
                                LLVMSetSuccessor(raw, i, tramp.as_mut_ptr());
                            }
                        }
                        for &(target, tramp) in &selected {
                            replace_phi_predecessor(&builder, target, *block, tramp);
                        }
                        added_blocks += selected.len();
                        func_modified = true;

                        for (i, &(target, tramp)) in selected.iter().enumerate() {
                            let edge_suffix = format!("{suffix}.{site_idx}.s{i}");
                            if let Some(num_bogus) = insert_opaque_guarded_edge(
                                &guard,
                                func,
                                tramp,
                                target,
                                &edge_suffix,
                            ) {
                                guarded_edges += 1;
                                added_blocks += num_bogus;
                            }
                        }
                    }
                }
            }

            if func_modified {
                // 注入的原子全局访问与谓词/helper 调用会违反原函数的内存/副作用属性。
                strip_memory_effect_attributes(func);
                pinfo!(
                    tag,
                    module,
                    "函数 {} 共纠缠 {} 条边 (新增 {} 个块), 纠缠后块数: {}",
                    func_name,
                    guarded_edges,
                    added_blocks,
                    func.count_basic_blocks()
                );
                pdebug!(
                    tag,
                    module,
                    "函数 {} 真实块统计: 命中 {}, 512 块门控拦截 {}, 模拟预算耗尽 {}, 回退克隆 {}",
                    func_name,
                    guard.real_edge_hits.get(),
                    guard.block_gate_skips.get(),
                    guard.budget_exhausted.get(),
                    guard.fallback_clones.get(),
                );
            }
        }

        // 候选非空时已创建 state/scratch 全局量，此外可能改写函数或链接谓词桩，
        // 不能声明 All（纯 twin 无需谓词桩）。
        PreservedAnalyses::None
    }
}
