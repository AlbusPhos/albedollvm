// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/basic_block_split.rs

//! 基本块切分混淆：长基本块随机切分，切分边由不透明谓词桩守卫；
//! 假分支插入克隆纯指令的垃圾块并汇回真实后继。

use std::collections::BTreeMap;

use lib_unknown::rand::core::{random, random_range};
use llvm_pass::inkwell::IntPredicate;
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::builder::Builder;
use llvm_pass::inkwell::context::ContextRef;
use llvm_pass::inkwell::module::Linkage;
use llvm_pass::inkwell::types::{BasicType, IntType};
use llvm_pass::inkwell::values::{
    AsValueRef, BasicValue, BasicValueEnum, FunctionValue, GlobalValue, InstructionValue, IntValue,
    Operand, PointerValue,
};
use llvm_pass::llvm_sys::core::{
    LLVMGetInstructionOpcode, LLVMGetTailCallKind, LLVMGetTypeKind, LLVMSetAlignment,
    LLVMSetVolatile, LLVMTypeOf,
};
use llvm_pass::llvm_sys::{LLVMOpcode, LLVMTailCallKind, LLVMTypeKind};
use llvm_pass::{BasicBlockExt, InstructionExt, ModulePass, ModuleRef, PreservedAnalyses};

use crate::utils::conf::CONFIG;
use crate::utils::conf::basic_block_split::{BasicBlockSplitConfig, PredLevel};
use crate::utils::conf::target_func::{FuncSymbol, TargetDecision};
use crate::utils::ir_utils::{
    BBS_PREDICATES, BbsPredicateTier, bbs_predicates_ir, link_ir_to_module,
};
use crate::*;

pub const PASS_NAME: &str = "BasicBlockSplit";
/// 噪声状态全局量名。
const NOISE_GV_NAME: &str = "__bbs_opaque_state";

/// 将 `total` 条指令随机切成若干段（每段至少 `min_segment`），返回累计切分点。
fn plan_split_positions(total: usize, desired_cuts: usize, min_segment: usize) -> Vec<usize> {
    let max_segments = total / min_segment;
    let max_cuts = max_segments.saturating_sub(1);
    let actual_cuts = desired_cuts.min(max_cuts);
    if actual_cuts == 0 {
        return Vec::new();
    }
    let segments = actual_cuts + 1;
    let mut lengths = vec![min_segment; segments];
    let mut extra = total - segments * min_segment;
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

/// 函数级跳过判定。
fn should_skip_function<'ctx>(
    tag: &str,
    func: FunctionValue<'ctx>,
    func_name: &str,
    cfg: &BasicBlockSplitConfig,
) -> bool {
    if func.as_global_value().is_declaration() {
        pdebug!(tag, "函数 {} 跳过: 只有声明, 没有函数体", func_name);
        return true;
    }
    // 展开器在异常路径直接调用 personality；注入调用可能破坏展开期行为。
    if func_name == "rust_eh_personality" {
        pdebug!(tag, "函数 {} 跳过: EH personality 例程不可切分", func_name);
        return true;
    }
    let block_count = func.count_basic_blocks() as usize;
    if block_count == 0 {
        pdebug!(tag, "函数 {} 跳过: 没有任何基本块", func_name);
        return true;
    }
    if block_count > cfg.max_total_blocks {
        pdebug!(
            tag,
            "函数 {} 跳过: 块数 {} 超过上限 {}",
            func_name,
            block_count,
            cfg.max_total_blocks
        );
        return true;
    }

    if cfg.per_block_skip {
        return false;
    }

    for bb in func.get_basic_blocks() {
        for inst in bb.get_instructions() {
            let inst_ref = inst.as_value_ref();
            // SAFETY: inst_ref 来自本模块存活指令，与当前 LLVMContext 一致。
            if unsafe { LLVMGetTypeKind(LLVMTypeOf(inst_ref)) } == LLVMTypeKind::LLVMTokenTypeKind {
                pdebug!(
                    tag,
                    "函数 {} 跳过: 含 token 型指令, 暂不支持异常路径",
                    func_name
                );
                return true;
            }
            // SAFETY: 同上，inst_ref 为存活 CallInst 时 LLVMGetTailCallKind 合法。
            let opcode = unsafe { LLVMGetInstructionOpcode(inst_ref) };
            if opcode == LLVMOpcode::LLVMCall
                && unsafe { LLVMGetTailCallKind(inst_ref) }
                    == LLVMTailCallKind::LLVMTailCallKindMustTail
            {
                pdebug!(
                    tag,
                    "函数 {} 跳过: 含 musttail 调用, 暂不支持切分",
                    func_name
                );
                return true;
            }
        }
        if let Some(term) = bb.get_terminator() {
            // SAFETY: term 是该块的存活终结指令。
            let opcode = unsafe { LLVMGetInstructionOpcode(term.as_value_ref()) };
            if is_blocking_terminator(opcode) {
                pdebug!(
                    tag,
                    "函数 {} 跳过: 含异常处理/间接跳转终结指令, 暂不支持",
                    func_name
                );
                return true;
            }
        }
    }
    false
}

/// EH / 间接跳转终结符：所在块不参与切分。
fn is_blocking_terminator(opcode: LLVMOpcode) -> bool {
    matches!(
        opcode,
        LLVMOpcode::LLVMInvoke
            | LLVMOpcode::LLVMCatchSwitch
            | LLVMOpcode::LLVMCleanupRet
            | LLVMOpcode::LLVMCatchRet
            | LLVMOpcode::LLVMResume
            | LLVMOpcode::LLVMIndirectBr
            | LLVMOpcode::LLVMCallBr
    )
}

/// 单块是否被排除（token 型指令、musttail 调用或 EH/间接跳转终结符）。
fn block_is_blocked(bb: BasicBlock<'_>) -> bool {
    for inst in bb.get_instructions() {
        let inst_ref = inst.as_value_ref();
        // SAFETY: inst 是块内存活指令。
        if unsafe { LLVMGetTypeKind(LLVMTypeOf(inst_ref)) } == LLVMTypeKind::LLVMTokenTypeKind {
            return true;
        }
        // SAFETY: 同上；musttail 要求调用后紧跟 ret，在块内切分可能破坏该相邻关系。
        if unsafe { LLVMGetInstructionOpcode(inst_ref) } == LLVMOpcode::LLVMCall
            && unsafe { LLVMGetTailCallKind(inst_ref) }
                == LLVMTailCallKind::LLVMTailCallKindMustTail
        {
            return true;
        }
    }
    matches!(
        bb.get_terminator()
            // SAFETY: terminator 是块内仍存活的指令（若有）。
            .map(|t| unsafe { LLVMGetInstructionOpcode(t.as_value_ref()) }),
        Some(op) if is_blocking_terminator(op)
    )
}

/// 收集可切分块（按指令数降序）。切分点为 `[start, terminator)` 范围内的累计下标。
fn collect_splittable_blocks<'ctx>(
    func: FunctionValue<'ctx>,
    cfg: &BasicBlockSplitConfig,
) -> Vec<(BasicBlock<'ctx>, Vec<InstructionValue<'ctx>>)> {
    let mut candidates = Vec::new();
    for bb in func.get_basic_blocks() {
        let is_landing_pad = matches!(
            // SAFETY: get_first_instruction 返回块内仍存活的指令（若有）。
            bb.get_first_instruction()
                .map(|inst| unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) }),
            Some(LLVMOpcode::LLVMLandingPad)
        );
        if is_landing_pad || (cfg.per_block_skip && block_is_blocked(bb)) {
            continue;
        }
        let Some(start) = bb.first_non_phi_or_dbg_or_alloca() else {
            continue;
        };
        let start_ref = start.as_value_ref();
        let mut insts = Vec::new();
        let mut started = false;
        for inst in bb.get_instructions() {
            if !started {
                if inst.as_value_ref() == start_ref {
                    started = true;
                } else {
                    continue;
                }
            }
            if inst.is_terminator() {
                break;
            }
            insts.push(inst);
        }
        if insts.len() >= cfg.min_block_insts {
            candidates.push((bb, insts));
        }
    }
    candidates.sort_by_key(|(_, insts)| std::cmp::Reverse(insts.len()));
    candidates
}

/// 安全克隆池的 opcode 白名单（纯运算/比较/类型转换）。
fn is_cloneable_opcode(opcode: LLVMOpcode) -> bool {
    matches!(
        opcode,
        LLVMOpcode::LLVMAdd
            | LLVMOpcode::LLVMFAdd
            | LLVMOpcode::LLVMSub
            | LLVMOpcode::LLVMFSub
            | LLVMOpcode::LLVMMul
            | LLVMOpcode::LLVMFMul
            | LLVMOpcode::LLVMUDiv
            | LLVMOpcode::LLVMSDiv
            | LLVMOpcode::LLVMFDiv
            | LLVMOpcode::LLVMURem
            | LLVMOpcode::LLVMSRem
            | LLVMOpcode::LLVMFRem
            | LLVMOpcode::LLVMShl
            | LLVMOpcode::LLVMLShr
            | LLVMOpcode::LLVMAShr
            | LLVMOpcode::LLVMAnd
            | LLVMOpcode::LLVMOr
            | LLVMOpcode::LLVMXor
            | LLVMOpcode::LLVMICmp
            | LLVMOpcode::LLVMFCmp
            | LLVMOpcode::LLVMTrunc
            | LLVMOpcode::LLVMZExt
            | LLVMOpcode::LLVMSExt
            | LLVMOpcode::LLVMFPToUI
            | LLVMOpcode::LLVMFPToSI
            | LLVMOpcode::LLVMUIToFP
            | LLVMOpcode::LLVMSIToFP
            | LLVMOpcode::LLVMFPTrunc
            | LLVMOpcode::LLVMFPExt
            | LLVMOpcode::LLVMPtrToInt
            | LLVMOpcode::LLVMBitCast
    )
}

/// 收集安全可克隆指令（白名单 opcode 且无抛出/副作用）。
fn build_safe_pool(func: FunctionValue) -> Vec<InstructionValue> {
    let mut pool = Vec::new();
    for bb in func.get_basic_blocks() {
        for inst in bb.get_instructions() {
            if inst.is_terminator() {
                continue;
            }
            // SAFETY: inst 存活于本函数 IR 中。
            let opcode = unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) };
            if !is_cloneable_opcode(opcode) {
                continue;
            }
            if inst.may_throw() || inst.may_have_side_effects() {
                continue;
            }
            pool.push(inst);
        }
    }
    pool
}

/// 取得或创建模块级噪声状态全局量（i32，随机初值）。
fn get_or_create_noise_gv<'ctx>(
    module: &llvm_pass::inkwell::module::Module<'ctx>,
    ctx: ContextRef<'ctx>,
) -> GlobalValue<'ctx> {
    if let Some(gv) = module.get_global(NOISE_GV_NAME) {
        return gv;
    }
    let i32_ty = ctx.i32_type();
    let gv = module.add_global(i32_ty, None, NOISE_GV_NAME);
    gv.set_linkage(Linkage::Internal);
    gv.set_alignment(4);
    let init = i32_ty.const_int(u64::from(random::<u32>()), false);
    gv.set_initializer(&init);
    gv
}

/// volatile 加载噪声状态，避免常量折叠。
fn load_noise<'ctx>(
    builder: &Builder<'ctx>,
    i32_ty: IntType<'ctx>,
    noise_gv: GlobalValue<'ctx>,
) -> IntValue<'ctx> {
    let ptr: PointerValue<'ctx> = noise_gv.as_pointer_value();
    let loaded = builder
        .build_load(i32_ty, ptr, "bbs.noise")
        .expect("build_load noise")
        .into_int_value();
    // SAFETY: loaded 是刚由 builder 生成并插入当前块的 load 指令。
    unsafe {
        LLVMSetVolatile(loaded.as_value_ref(), 1);
        LLVMSetAlignment(loaded.as_value_ref(), 4);
    }
    loaded
}

/// 按层级配置从已链接的谓词桩中抽取一个。
fn pick_predicate_fn<'ctx>(
    cfg: &BasicBlockSplitConfig,
    pred_fns: &[FunctionValue<'ctx>],
) -> FunctionValue<'ctx> {
    let tier = match cfg.pred_level {
        PredLevel::Fast => BbsPredicateTier::Fast,
        PredLevel::Medium => BbsPredicateTier::Medium,
        PredLevel::Heavy => BbsPredicateTier::Heavy,
        // 与 lib-unknown-opaque 宏 opaque_true! 默认权重一致（4:2:1）
        PredLevel::Mixed => match random_range(0..7u32) {
            0..=3 => BbsPredicateTier::Fast,
            4..=5 => BbsPredicateTier::Medium,
            _ => BbsPredicateTier::Heavy,
        },
    };
    let candidates: Vec<usize> = BBS_PREDICATES
        .iter()
        .enumerate()
        .filter(|(_, spec)| spec.tier == tier)
        .map(|(idx, _)| idx)
        .collect();
    pred_fns[candidates[random_range(0..candidates.len())]]
}

/// 守卫边插入的共享上下文。
struct GuardContext<'a, 'ctx> {
    ctx: ContextRef<'ctx>,
    builder: &'a Builder<'ctx>,
    cfg: &'a BasicBlockSplitConfig,
    noise_gv: GlobalValue<'ctx>,
    pool: &'a [InstructionValue<'ctx>],
    pred_fns: &'a [FunctionValue<'ctx>],
}

/// 在 `prev` 与 `real_next` 之间插入不透明谓词守卫边与垃圾块，返回垃圾块数。
fn insert_opaque_guarded_edge<'ctx>(
    g: &GuardContext<'_, 'ctx>,
    func: FunctionValue<'ctx>,
    prev: BasicBlock<'ctx>,
    real_next: BasicBlock<'ctx>,
    suffix: &str,
) -> usize {
    let ctx = g.ctx;
    let builder = g.builder;
    let cfg = g.cfg;
    let noise_gv = g.noise_gv;
    let pool = g.pool;
    let pred_fns = g.pred_fns;
    let i32_ty = ctx.i32_type();
    let i64_ty = ctx.i64_type();
    let noise_ptr: PointerValue<'ctx> = noise_gv.as_pointer_value();

    if let Some(term) = prev.get_terminator() {
        term.erase_from_basic_block();
    }

    let num_bogus = random_range(cfg.bogus_min..=cfg.bogus_max);
    let mut bogus_blocks: Vec<BasicBlock<'ctx>> = Vec::with_capacity(num_bogus);
    let mut layout_anchor = prev;
    for i in 0..num_bogus {
        let bogus = ctx.append_basic_block(func, &format!("bbs.bogus{suffix}_{i}"));
        let _ = bogus.move_after(layout_anchor);
        layout_anchor = bogus;
        bogus_blocks.push(bogus);
    }

    builder.position_at_end(prev);
    let noise = load_noise(builder, i32_ty, noise_gv);
    let x = builder
        .build_xor(
            noise,
            i32_ty.const_int(u64::from(random::<u32>()), false),
            "bbs.x",
        )
        .expect("xor noise");
    let x64 = builder
        .build_int_z_extend(x, i64_ty, "bbs.x64")
        .expect("zext noise to i64");
    let pred_fn = pick_predicate_fn(cfg, pred_fns);
    let call = builder
        .build_call(pred_fn, &[x64.into()], "bbs.pred")
        .expect("call opaque predicate");
    let result = call.try_as_basic_value().unwrap_basic().into_int_value();
    let cond = builder
        .build_int_compare(
            IntPredicate::NE,
            result,
            result.get_type().const_zero(),
            "bbs.pred.cmp",
        )
        .expect("predicate cmp");
    if random_range(0..2u32) == 0 {
        builder
            .build_conditional_branch(cond, bogus_blocks[0], real_next)
            .expect("guarded branch");
    } else {
        builder
            .build_conditional_branch(cond, real_next, bogus_blocks[0])
            .expect("guarded branch");
    }

    for (i, &bogus) in bogus_blocks.iter().enumerate() {
        builder.position_at_end(bogus);
        let noise = load_noise(builder, i32_ty, noise_gv);

        // SAFETY: noise 是刚生成的存活 load 值。
        let i32_ty_ptr = unsafe { LLVMTypeOf(noise.as_value_ref()) } as usize;
        let mut locals: BTreeMap<usize, Vec<BasicValueEnum<'ctx>>> = BTreeMap::new();
        locals.entry(i32_ty_ptr).or_default().push(noise.into());

        let bogus_inst_count = random_range(3..=8usize);
        if !pool.is_empty() {
            for j in 0..bogus_inst_count {
                let orig = pool[random_range(0..pool.len())];
                let num_ops = orig.get_num_operands();
                let mut new_ops: Vec<BasicValueEnum<'ctx>> = Vec::with_capacity(num_ops as usize);
                let mut can_build = true;
                for op_idx in 0..num_ops {
                    let Some(Operand::Value(op_val)) = orig.get_operand(op_idx) else {
                        can_build = false;
                        break;
                    };
                    // SAFETY: op_val 来自存活原指令的操作数。
                    let op_ty_ptr = unsafe { LLVMTypeOf(op_val.as_value_ref()) } as usize;
                    if let Some(vars) = locals.get(&op_ty_ptr)
                        && !vars.is_empty()
                    {
                        new_ops.push(vars[random_range(0..vars.len())]);
                        continue;
                    }
                    match op_val {
                        BasicValueEnum::IntValue(iv) => {
                            let cst: IntValue<'ctx> =
                                iv.get_type().const_int(random::<u64>() % 100, false);
                            locals.entry(op_ty_ptr).or_default().push(cst.into());
                            new_ops.push(cst.into());
                        }
                        BasicValueEnum::FloatValue(fv) => {
                            let cst = fv.get_type().const_float(1.0);
                            locals.entry(op_ty_ptr).or_default().push(cst.into());
                            new_ops.push(cst.into());
                        }
                        _ => {
                            can_build = false;
                            break;
                        }
                    }
                }
                if !can_build || new_ops.len() != num_ops as usize {
                    continue;
                }
                let cloned = orig.explicit_clone();
                // 类型分桶保证操作数类型一致；仍显式检查，避免残留原操作数引用未支配值。
                let mut operands_ok = true;
                for (k, op) in new_ops.iter().enumerate() {
                    operands_ok &= cloned.set_operand(k as u32, *op);
                }
                if !operands_ok {
                    cloned.erase_from_basic_block();
                    continue;
                }
                builder.insert_instruction(&cloned, Some(&format!("bbs.gbg.{i}_{j}")));
                // SAFETY: cloned 是存活指令；白名单 opcode 结果必为基本值类型。
                let result_ty_ptr = unsafe { LLVMTypeOf(cloned.as_value_ref()) } as usize;
                let cloned_val = unsafe { BasicValueEnum::new(cloned.as_value_ref()) };
                locals.entry(result_ty_ptr).or_default().push(cloned_val);
            }
        }

        // 回写噪声状态，防止垃圾指令链被 DCE。
        let final_val: IntValue<'ctx> = match locals.get(&i32_ty_ptr).and_then(|vars| vars.last()) {
            Some(BasicValueEnum::IntValue(v)) => *v,
            _ => noise,
        };
        let mixed = builder
            .build_xor(
                final_val,
                i32_ty.const_int(u64::from(random::<u32>()), false),
                "bbs.garbage.end",
            )
            .expect("xor garbage tail");
        let store = builder.build_store(noise_ptr, mixed).expect("store noise");
        let _ = store.set_volatile(true);
        // SAFETY: store 是刚由 builder 生成的存活 store 指令。
        unsafe {
            LLVMSetAlignment(store.as_value_ref(), 4);
        }

        let next_bogus = bogus_blocks.get(i + 1).copied();
        match next_bogus {
            Some(next) => match random_range(0..3u32) {
                0 => {
                    builder.build_unconditional_branch(next).expect("bogus br");
                }
                1 => {
                    let fake = builder
                        .build_int_compare(
                            IntPredicate::EQ,
                            mixed,
                            i32_ty.const_int(u64::from(random::<u32>() % 256), false),
                            "bbs.gbg.cond",
                        )
                        .expect("bogus cmp");
                    builder
                        .build_conditional_branch(fake, next, real_next)
                        .expect("bogus condbr");
                }
                _ => {
                    let fake = builder
                        .build_int_compare(
                            IntPredicate::UGT,
                            mixed,
                            i32_ty.const_int(u64::from(random::<u32>() % 128), false),
                            "bbs.gbg.cond2",
                        )
                        .expect("bogus cmp");
                    builder
                        .build_conditional_branch(fake, real_next, next)
                        .expect("bogus condbr");
                }
            },
            None => match random_range(0..3u32) {
                0 => {
                    builder
                        .build_unconditional_branch(real_next)
                        .expect("bogus br");
                }
                1 => {
                    // 末尾垃圾块不得自环，否则可能永远等不到相等值而死循环。
                    let fake = builder
                        .build_int_compare(
                            IntPredicate::EQ,
                            mixed,
                            i32_ty.const_int(u64::from(random::<u32>() & 0xFF), false),
                            "bbs.gbg.cond",
                        )
                        .expect("bogus cmp");
                    builder
                        .build_conditional_branch(fake, real_next, real_next)
                        .expect("bogus condbr");
                }
                _ => {
                    let num_cases = random_range(1..=4usize);
                    let mut cases: Vec<(IntValue<'ctx>, BasicBlock<'ctx>)> =
                        Vec::with_capacity(num_cases);
                    let mut used_cases: Vec<u64> = Vec::with_capacity(num_cases);
                    while cases.len() < num_cases {
                        let value = random::<u64>() % 1024;
                        if used_cases.contains(&value) {
                            continue;
                        }
                        used_cases.push(value);
                        cases.push((i32_ty.const_int(value, false), real_next));
                    }
                    builder
                        .build_switch(mixed, real_next, &cases)
                        .expect("bogus switch");
                }
            },
        }
    }

    num_bogus
}

/// 预规划的函数；候选块与克隆池在任何修改前算好，便于后置谓词桩链接。
struct PlannedFunction<'ctx> {
    func: FunctionValue<'ctx>,
    name: String,
    force: bool,
    pool: Vec<InstructionValue<'ctx>>,
    candidates: Vec<(BasicBlock<'ctx>, Vec<InstructionValue<'ctx>>)>,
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
        let ctx = inkwell_module.get_context();

        let mut eligible: Vec<PlannedFunction<'_>> = Vec::new();
        for func in inkwell_module.get_functions() {
            let func_name = func.get_name().to_string_lossy().into_owned();
            if should_skip_function(tag, func, &func_name, cfg) {
                continue;
            }
            let force = match CONFIG
                .target_func
                .decide_symbol(&FuncSymbol::new(&func_name), PASS_NAME)
            {
                TargetDecision::Skip => continue,
                TargetDecision::Explicit { .. } => true,
                TargetDecision::Abstain => random_range(1..=100u8) <= cfg.prob_pct,
            };
            let candidates = collect_splittable_blocks(func, cfg);
            if candidates.is_empty() {
                continue;
            }
            eligible.push(PlannedFunction {
                func,
                name: func_name,
                force,
                pool: build_safe_pool(func),
                candidates,
            });
        }
        let any_will_split = eligible.iter().any(|p| p.force || cfg.mandatory_blocks > 0);
        if eligible.is_empty() || !any_will_split {
            pdebug!(tag, module, "当前模块没有可切分的函数。");
            return PreservedAnalyses::All;
        }

        // 确实需要切分时才链接谓词桩，并在修改函数前一次解析全部符号。
        let predicates_ready = (|| -> Result<Vec<FunctionValue<'_>>, String> {
            let ir_text = bbs_predicates_ir()?;
            link_ir_to_module(&inkwell_module, ir_text, true).map_err(|e| e.to_string())?;
            let mut fns = Vec::with_capacity(BBS_PREDICATES.len());
            for spec in BBS_PREDICATES {
                match inkwell_module.get_function(spec.name) {
                    Some(f) => fns.push(f),
                    None => return Err(format!("谓词桩符号 {} 未在链接后的模块中找到", spec.name)),
                }
            }
            Ok(fns)
        })();
        let pred_fns = match predicates_ready {
            Ok(fns) => fns,
            Err(err) => {
                perror!(tag, module, "生成/链接不透明谓词桩失败: {}", err);
                return PreservedAnalyses::All;
            }
        };

        let noise_gv = get_or_create_noise_gv(&inkwell_module, ctx);
        let builder = ctx.create_builder();
        let suffix = format!("_{:x}", random::<u64>());

        let mut any_modified = false;
        for planned in &eligible {
            let func = &planned.func;
            let func_name = &planned.name;
            let force = planned.force;
            let guard = GuardContext {
                ctx,
                builder: &builder,
                cfg,
                noise_gv,
                pool: &planned.pool,
                pred_fns: &pred_fns,
            };
            let candidates = &planned.candidates;

            let mut total_splits = 0usize;
            let mut added_blocks = 0usize;
            let mut func_modified = false;

            for (cand_idx, (bb, insts)) in candidates.iter().enumerate() {
                if added_blocks >= cfg.max_added_blocks {
                    pdebug!(
                        tag,
                        module,
                        "函数 {} 已达新增块上限 {}, 停止切分",
                        func_name,
                        cfg.max_added_blocks
                    );
                    break;
                }
                if !force && cand_idx >= cfg.mandatory_blocks {
                    break;
                }

                let desired = random_range(1..=cfg.max_splits_per_block);
                let positions = plan_split_positions(insts.len(), desired, cfg.min_segment_insts);
                if positions.is_empty() {
                    continue;
                }

                let mut cur = *bb;
                for &pos in &positions {
                    if added_blocks >= cfg.max_added_blocks {
                        break;
                    }
                    if pos >= insts.len() {
                        continue;
                    }
                    let split_pt = insts[pos];
                    let next = cur.split_at(split_pt, &format!("bbs.split{suffix}.{total_splits}"));
                    total_splits += 1;
                    let edge_suffix = format!("{suffix}.{total_splits}");
                    let num_bogus =
                        insert_opaque_guarded_edge(&guard, *func, cur, next, &edge_suffix);
                    added_blocks += 1 + num_bogus;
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
    fn plan_positions_respects_min_segment() {
        for _ in 0..50 {
            let pos = plan_split_positions(5, 10, 2);
            assert_eq!(pos.len(), 1);
            assert!((2..=3).contains(&pos[0]));
        }
        // 指令不足一刀
        assert!(plan_split_positions(3, 10, 2).is_empty());
        assert!(plan_split_positions(0, 10, 2).is_empty());
        // 大块：切点间隔至少 min_segment，尾段也至少 min_segment
        for _ in 0..50 {
            let pos = plan_split_positions(100, 3, 2);
            assert_eq!(pos.len(), 3);
            let mut prev = 0;
            for &p in &pos {
                assert!(p - prev >= 2);
                prev = p;
            }
            assert!(100 - prev >= 2);
        }
    }
}
