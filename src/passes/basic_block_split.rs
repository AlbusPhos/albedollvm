// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/basic_block_split.rs

//! 基本块切分混淆：将长基本块随机切分为多个子块并留下无条件 `br`；
//! 不透明谓词守卫与假边构造由 `control_flow_entanglement` 负责；配置见
//! `[basic_block_split]` 与 `docs/passes/basic_block_split.md`。

use lib_unknown::rand::core::{random, random_range};
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue, InstructionValue};
use llvm_pass::llvm_sys::LLVMOpcode;
use llvm_pass::llvm_sys::core::{LLVMGetCalledValue, LLVMGetInstructionOpcode, LLVMGetValueName2};
use llvm_pass::{BasicBlockExt, InstructionExt, ModulePass, ModuleRef, PreservedAnalyses};

use crate::utils::conf::CONFIG;
use crate::utils::conf::basic_block_split::BasicBlockSplitConfig;
use crate::utils::conf::target_func::{FuncSymbol, PassRule, TargetDecision};
use crate::utils::ir_utils::function_has_enum_attribute;
use crate::*;

pub const PASS_NAME: &str = "BasicBlockSplit";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "basic_block_split";

/// 每个切分子段的最小指令数（结构不变量，不作为配置暴露）。
const MIN_SEGMENT_INSTS: usize = 2;
/// 基本块参与切分所需最小指令数（恰好能切出两段；不含 PHI/dbg/alloca、
/// 入口 / pad 钉住指令与终结符）。
const MIN_BLOCK_INSTS: usize = 2 * MIN_SEGMENT_INSTS;

/// 按 `split_pct` 计算单函数目标新增块预算（向上取整）。
fn target_budget(max_added_blocks: usize, split_pct: u8) -> usize {
    if max_added_blocks == 0 || split_pct == 0 {
        return 0;
    }
    let pct = usize::from(split_pct.min(100));
    max_added_blocks.saturating_mul(pct).div_ceil(100)
}

/// 由块指令数推导的凹曲线目标刀数：
/// `ceil(sqrt(ceil(len / MIN_SEGMENT_INSTS))) - 1`，随块增大增速递减。
fn curve_target_cuts(inst_len: usize) -> usize {
    let units = inst_len.div_ceil(MIN_SEGMENT_INSTS);
    if units == 0 {
        return 0;
    }
    let mut segments = units.isqrt();
    if segments * segments < units {
        segments += 1;
    }
    segments.saturating_sub(1)
}

/// 按已有降序候选块规划每个块的切分刀数：
/// 先按曲线与块容量得到目标刀数，再受目标预算硬上限约束。
fn plan_cuts_for_blocks<I>(block_lens: I, max_added_blocks: usize, split_pct: u8) -> Vec<usize>
where
    I: IntoIterator<Item = usize>,
{
    let mut remaining = target_budget(max_added_blocks, split_pct);
    block_lens
        .into_iter()
        .map(|len| {
            if remaining == 0 {
                return 0;
            }
            let cap = (len / MIN_SEGMENT_INSTS).saturating_sub(1);
            let cuts = cap.min(curve_target_cuts(len)).min(remaining);
            remaining -= cuts;
            cuts
        })
        .collect()
}

/// 将 `total` 条指令随机切成若干段（每段至少 `MIN_SEGMENT_INSTS`），返回累计切分点。
fn plan_split_positions(total: usize, desired_cuts: usize) -> Vec<usize> {
    let max_segments = total / MIN_SEGMENT_INSTS;
    let max_cuts = max_segments.saturating_sub(1);
    let actual_cuts = desired_cuts.min(max_cuts);
    if actual_cuts == 0 {
        return Vec::new();
    }
    let segments = actual_cuts + 1;
    let mut lengths = vec![MIN_SEGMENT_INSTS; segments];
    let mut extra = total - segments * MIN_SEGMENT_INSTS;
    while extra > 0 {
        let idx = random_range(0..segments);
        lengths[idx] += 1;
        extra -= 1;
    }
    let mut positions = Vec::with_capacity(actual_cuts);
    let mut cum = 0usize;
    for len in &lengths[..segments - 1] {
        cum += len;
        positions.push(cum);
    }
    positions
}

/// 不依赖配置的函数级跳过判定。
fn should_skip_function<'ctx>(tag: &str, func: FunctionValue<'ctx>, func_name: &str) -> bool {
    if func.as_global_value().is_declaration() {
        pdebug!(tag, "函数 {} 跳过: 只有声明, 没有函数体", func_name);
        return true;
    }
    // EH personality 由展开器直接调用，保守跳过切分。
    if func_name == "rust_eh_personality" {
        pdebug!(tag, "函数 {} 跳过: EH personality 例程不可切分", func_name);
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

    false
}

/// 入口块必须原地保留的指令：`alloca`（含动态大小）与入口专用 intrinsic
/// （`llvm.localescape` / `llvm.stackprotector` / `llvm.coro.*`）。
///
/// 钉住全部入口 alloca 保持栈分配位置稳定；`localescape` 的静态 alloca 与
/// `coro.id` 等还必须留在入口块/入口序列，否则 verifier 会拒绝。
fn is_entry_pinned(inst: InstructionValue<'_>) -> bool {
    let raw = inst.as_value_ref();
    // SAFETY: inst 是存活指令；被调名称字节仅在调用期间借用。
    unsafe {
        match LLVMGetInstructionOpcode(raw) {
            LLVMOpcode::LLVMAlloca => return true,
            LLVMOpcode::LLVMCall => {}
            _ => return false,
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
        name.starts_with(b"llvm.localescape")
            || name.starts_with(b"llvm.stackprotector")
            || name.starts_with(b"llvm.coro.")
    }
}

/// EH pad 指令：必须是所在块的首条非 PHI 指令，切分只能发生在它之后。
fn is_eh_pad_instruction(opcode: LLVMOpcode) -> bool {
    matches!(
        opcode,
        LLVMOpcode::LLVMLandingPad | LLVMOpcode::LLVMCatchPad | LLVMOpcode::LLVMCleanupPad
    )
}

/// 收集基本块内允许移动的指令区间 `[floor, terminator)`；不可切时返回 `None`。
///
/// `floor` 取首个合法插入点与“必须钉在块首的指令”之后位置的较大者：
/// 入口块钉住 [`is_entry_pinned`]，EH pad 块钉住 pad 指令。`catchswitch` 块整体
/// 不切；其余终结符（含 `invoke` / `callbr` / `indirectbr` / `resume` /
/// `catchret` / `cleanupret`）始终留在尾块，因此不限制切点。`musttail` 调用要求
/// 紧跟 `ret`，而切分保证尾段至少 `MIN_SEGMENT_INSTS` 条指令，故二者不会被分开。
fn splittable_range<'ctx>(
    bb: BasicBlock<'ctx>,
    is_entry: bool,
) -> Option<Vec<InstructionValue<'ctx>>> {
    let all: Vec<InstructionValue<'ctx>> = bb.get_instructions().collect();
    let mut floor = 0usize;
    let mut term = all.len();
    for (idx, inst) in all.iter().enumerate() {
        let raw = inst.as_value_ref();
        // SAFETY: inst 是块内存活指令。
        let opcode = unsafe { LLVMGetInstructionOpcode(raw) };
        if opcode == LLVMOpcode::LLVMCatchSwitch {
            return None;
        }
        if inst.is_terminator() {
            term = idx;
            break;
        }
        if (is_entry && is_entry_pinned(*inst)) || is_eh_pad_instruction(opcode) {
            floor = idx + 1;
        }
    }
    let start = bb.first_non_phi_or_dbg_or_alloca()?;
    let start_ref = start.as_value_ref();
    let start_idx = all
        .iter()
        .position(|inst| inst.as_value_ref() == start_ref)?;
    let from = floor.max(start_idx);
    (from < term).then(|| all[from..term].to_vec())
}

/// 检查函数原始块数是否超过 `skip_total_blocks` 安全阈值；`0` 表示无上限。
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

/// 收集可切分块（按可切区间指令数降序）。切分点为区间内的累计下标。
fn collect_splittable_blocks(func: FunctionValue) -> Vec<(BasicBlock, Vec<InstructionValue>)> {
    let entry = func.get_first_basic_block();
    let entry_ptr = entry.map(|bb| bb.as_mut_ptr());
    let mut candidates = Vec::new();
    for bb in func.get_basic_blocks() {
        let Some(insts) = splittable_range(bb, Some(bb.as_mut_ptr()) == entry_ptr) else {
            continue;
        };
        if insts.len() >= MIN_BLOCK_INSTS {
            candidates.push((bb, insts));
        }
    }
    candidates.sort_by_key(|(_, insts)| std::cmp::Reverse(insts.len()));
    candidates
}

/// 预规划的函数；候选块在任何修改前算好。
struct PlannedFunction<'ctx> {
    func: FunctionValue<'ctx>,
    name: String,
    cfg: BasicBlockSplitConfig,
    candidates: Vec<(BasicBlock<'ctx>, Vec<InstructionValue<'ctx>>)>,
}

/// 判断该函数是否至少存在一次可行切分，避免无意义的函数遍历。
fn planned_may_split(planned: &PlannedFunction<'_>) -> bool {
    if planned.candidates.is_empty() {
        return false;
    }
    if target_budget(planned.cfg.max_added_blocks, planned.cfg.split_pct) == 0 {
        return false;
    }
    planned
        .candidates
        .iter()
        .any(|(_, insts)| insts.len() / MIN_SEGMENT_INSTS >= 2)
}

pub struct BasicBlockSplitPass;

impl ModulePass for BasicBlockSplitPass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.basic_block_split;
        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        let inkwell_module = module.as_inkwell();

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
                    .and_then(PassRule::as_basic_block_split)
                    .map_or_else(|| cfg.clone(), |rule| rule.resolve(cfg)),
                TargetDecision::Abstain => {
                    if random_range(1..=100u8) > cfg.other_pct {
                        pdebug!(tag, "函数 {} 跳过: 未命中 other_pct 抽样", func_name);
                        continue;
                    }
                    cfg.clone()
                }
            };
            if exceeds_skip_total_blocks(tag, func, &func_name, effective_cfg.skip_total_blocks) {
                continue;
            }
            let candidates = collect_splittable_blocks(func);
            if candidates.is_empty() {
                continue;
            }
            eligible.push(PlannedFunction {
                func,
                name: func_name,
                cfg: effective_cfg,
                candidates,
            });
        }
        let any_will_split = eligible.iter().any(planned_may_split);
        if eligible.is_empty() || !any_will_split {
            pdebug!(tag, module, "当前模块没有可切分的函数。");
            return PreservedAnalyses::All;
        }

        let mut any_modified = false;
        let suffix = format!("_{:x}", random::<u64>());

        for planned in &eligible {
            let func = &planned.func;
            let func_name = &planned.name;
            let planned_cfg = &planned.cfg;
            let candidates = &planned.candidates;
            let budget = target_budget(planned_cfg.max_added_blocks, planned_cfg.split_pct);
            let cuts_plan = plan_cuts_for_blocks(
                candidates.iter().map(|(_, insts)| insts.len()),
                planned_cfg.max_added_blocks,
                planned_cfg.split_pct,
            );

            let mut total_splits = 0usize;
            let mut added_blocks = 0usize;
            let mut func_modified = false;
            let mut logged_budget = false;

            for ((bb, insts), desired_cuts) in candidates.iter().zip(cuts_plan) {
                if desired_cuts == 0 {
                    if !logged_budget && budget > 0 && added_blocks >= budget {
                        pdebug!(
                            tag,
                            module,
                            "函数 {} 已达目标新增块预算 {} (split_pct={}%), 停止切分",
                            func_name,
                            budget,
                            planned_cfg.split_pct
                        );
                        logged_budget = true;
                    }
                    continue;
                }
                let positions = plan_split_positions(insts.len(), desired_cuts);
                if positions.is_empty() {
                    continue;
                }

                let mut cur = *bb;
                for &pos in &positions {
                    if pos >= insts.len() {
                        continue;
                    }
                    let split_pt = insts[pos];
                    let next = cur.split_at(split_pt, &format!("bbs.split{suffix}.{total_splits}"));
                    total_splits += 1;
                    added_blocks += 1;
                    func_modified = true;
                    cur = next;
                }
            }

            if func_modified {
                any_modified = true;
                pinfo!(
                    tag,
                    module,
                    "函数 {} 共切分 {} 刀 (新增 {} 个块), 切分后块数: {}",
                    func_name,
                    total_splits,
                    added_blocks,
                    func.count_basic_blocks()
                );
            }
        }

        if any_modified {
            PreservedAnalyses::None
        } else {
            PreservedAnalyses::All
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_budget_rounds_up_and_clamps() {
        assert_eq!(target_budget(30, 100), 30);
        assert_eq!(target_budget(30, 50), 15);
        assert_eq!(target_budget(30, 33), 10);
        assert_eq!(target_budget(30, 1), 1);
        assert_eq!(target_budget(30, 0), 0);
        assert_eq!(target_budget(0, 100), 0);
        assert_eq!(target_budget(10, 150), 10);
    }

    #[test]
    fn curve_target_cuts_is_monotonic_and_bounded() {
        assert_eq!(curve_target_cuts(5), 1);
        assert_eq!(curve_target_cuts(10), 2);
        assert_eq!(curve_target_cuts(20), 3);
        assert_eq!(curve_target_cuts(40), 4);
        assert_eq!(curve_target_cuts(80), 6);
        assert_eq!(curve_target_cuts(160), 8);
        for len in MIN_BLOCK_INSTS..=2048 {
            let cap = len / MIN_SEGMENT_INSTS - 1;
            let cuts = curve_target_cuts(len);
            assert!(
                (1..=cap).contains(&cuts),
                "len={len} 时曲线刀数 {cuts} 应落在 1..={cap}"
            );
        }
    }

    #[test]
    fn plan_cuts_for_blocks_respects_budget_and_order() {
        let lens = [40, 20, 10, 5];
        assert_eq!(plan_cuts_for_blocks(lens, 30, 100), vec![4, 3, 2, 1]);
        assert_eq!(plan_cuts_for_blocks(lens, 5, 100), vec![4, 1, 0, 0]);
        assert_eq!(plan_cuts_for_blocks(lens, 10, 50), vec![4, 1, 0, 0]);
        assert_eq!(plan_cuts_for_blocks(lens, 30, 1), vec![1, 0, 0, 0]);
        assert_eq!(plan_cuts_for_blocks(lens, 30, 0), vec![0, 0, 0, 0]);
        assert_eq!(plan_cuts_for_blocks(lens, 0, 100), vec![0, 0, 0, 0]);
    }

    #[test]
    fn plan_positions_respects_min_segment() {
        for _ in 0..50 {
            let pos = plan_split_positions(5, 10);
            assert_eq!(pos.len(), 1);
            assert!((2..=3).contains(&pos[0]));
        }
        // 指令不足一刀
        assert!(plan_split_positions(3, 10).is_empty());
        assert!(plan_split_positions(0, 10).is_empty());
        // 大块：切点间隔至少 MIN_SEGMENT_INSTS，尾段也至少 MIN_SEGMENT_INSTS
        for _ in 0..50 {
            let pos = plan_split_positions(100, 3);
            assert_eq!(pos.len(), 3);
            let mut prev = 0;
            for &p in &pos {
                assert!(p - prev >= MIN_SEGMENT_INSTS);
                prev = p;
            }
            assert!(100 - prev >= MIN_SEGMENT_INSTS);
        }
    }
}
