// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/instruction_substitute.rs

//! MBA 指令替换与常量分裂：把整数二元运算与 eq/ne 比较替换为加权随机选中的
//! MBA 等价表达式，并把指令中的 `ConstantInt` 操作数分裂为与函数级共享噪音对
//! 组合的 opaque 表达式；函数选择复用 `target_func`（规则键
//! `instruction_substitute`），配置见 `[instruction_substitute]`。

use lib_unknown::rand::core::{random, random_range};
use llvm_pass::inkwell::IntPredicate;
use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::builder::Builder;
use llvm_pass::inkwell::context::ContextRef;
use llvm_pass::inkwell::module::{Linkage, Module};
use llvm_pass::inkwell::types::IntType;
use llvm_pass::inkwell::values::{
    AsValueRef, BasicValueEnum, FunctionValue, GlobalValue, InstructionValue, IntValue, Operand,
};
use llvm_pass::llvm_sys::core::{
    LLVMGetBasicBlockTerminator, LLVMGetCallSiteEnumAttribute, LLVMGetCalledValue,
    LLVMGetEntryBasicBlock, LLVMGetICmpPredicate, LLVMGetInstructionOpcode, LLVMGetIntTypeWidth,
    LLVMGetIntrinsicID, LLVMGetNumOperands, LLVMGetNumSuccessors, LLVMGetOperand,
    LLVMGetPreviousInstruction, LLVMGetSuccessor, LLVMGetTailCallKind, LLVMGetTypeKind,
    LLVMIsAConstantInt, LLVMIsAFunction, LLVMReplaceAllUsesWith, LLVMSetAlignment, LLVMSetOperand,
    LLVMSetVolatile, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::{LLVMBasicBlockRef, LLVMValueRef};
use llvm_pass::llvm_sys::{
    LLVMAttributeIndex, LLVMIntPredicate, LLVMOpcode, LLVMTailCallKind, LLVMTypeKind,
};
use llvm_pass::{BasicBlockExt, InstructionExt, ModulePass, ModuleRef, PreservedAnalyses};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::utils::conf::CONFIG;
use crate::utils::conf::instruction_substitute::InstructionSubstituteConfig;
use crate::utils::conf::target_func::{FuncSymbol, PassRule, TargetDecision};
use crate::utils::ir_utils::{get_phi_incoming_terminator, is_non_insertable_eh_opcode};
use crate::{pdebug, perror, pinfo};

pub const PASS_NAME: &str = "InstructionSubstitute";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "instruction_substitute";
const NOISE_GLOBAL_NAME: &str = "__is_noise_pool";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinOpKind {
    Add,
    Sub,
    Xor,
    And,
    Or,
}

impl BinOpKind {
    #[inline]
    fn from_opcode(opcode: LLVMOpcode) -> Option<Self> {
        match opcode {
            LLVMOpcode::LLVMAdd => Some(Self::Add),
            LLVMOpcode::LLVMSub => Some(Self::Sub),
            LLVMOpcode::LLVMXor => Some(Self::Xor),
            LLVMOpcode::LLVMAnd => Some(Self::And),
            LLVMOpcode::LLVMOr => Some(Self::Or),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubstVariant {
    AddXorAnd,
    AddOrAnd,
    SubXorAndNot,
    SubViaNeg,
    XorOrSubAnd,
    XorAddSubAnd,
    AndOrSubXor,
    AndDeMorgan,
    OrAndAddXor,
    OrDeMorgan,
}

const ADD_VARIANTS: &[SubstVariant] = &[SubstVariant::AddXorAnd, SubstVariant::AddOrAnd];
const SUB_VARIANTS: &[SubstVariant] = &[SubstVariant::SubXorAndNot, SubstVariant::SubViaNeg];
const XOR_VARIANTS: &[SubstVariant] = &[SubstVariant::XorOrSubAnd, SubstVariant::XorAddSubAnd];
const AND_VARIANTS: &[SubstVariant] = &[SubstVariant::AndOrSubXor, SubstVariant::AndDeMorgan];
const OR_VARIANTS: &[SubstVariant] = &[SubstVariant::OrAndAddXor, SubstVariant::OrDeMorgan];

#[inline]
fn variants_for_binop(kind: BinOpKind) -> &'static [SubstVariant] {
    match kind {
        BinOpKind::Add => ADD_VARIANTS,
        BinOpKind::Sub => SUB_VARIANTS,
        BinOpKind::Xor => XOR_VARIANTS,
        BinOpKind::And => AND_VARIANTS,
        BinOpKind::Or => OR_VARIANTS,
    }
}

#[inline]
fn variant_weight(cfg: &InstructionSubstituteConfig, variant: SubstVariant) -> u32 {
    match variant {
        SubstVariant::AddXorAnd => cfg.add_xorand_weight,
        SubstVariant::AddOrAnd => cfg.add_orand_weight,
        SubstVariant::SubXorAndNot => cfg.sub_xorandnot_weight,
        SubstVariant::SubViaNeg => cfg.sub_vianeg_weight,
        SubstVariant::XorOrSubAnd => cfg.xor_orsuband_weight,
        SubstVariant::XorAddSubAnd => cfg.xor_addsuband_weight,
        SubstVariant::AndOrSubXor => cfg.and_orsubxor_weight,
        SubstVariant::AndDeMorgan => cfg.and_demorgan_weight,
        SubstVariant::OrAndAddXor => cfg.or_andaddxor_weight,
        SubstVariant::OrDeMorgan => cfg.or_demorgan_weight,
    }
}

#[inline]
fn const_one<'ctx>(ty: IntType<'ctx>) -> IntValue<'ctx> {
    ty.const_int(1, false)
}

fn build_add_xor_and<'ctx>(
    builder: &Builder<'ctx>,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let x = builder.build_xor(a, b, "is.add.xor").ok()?;
    let and_ab = builder.build_and(a, b, "is.add.and").ok()?;
    let shl = builder
        .build_left_shift(and_ab, const_one(and_ab.get_type()), "is.add.shl")
        .ok()?;
    builder.build_int_add(x, shl, "is.add.res").ok()
}

fn build_add_or_and<'ctx>(
    builder: &Builder<'ctx>,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let or = builder.build_or(a, b, "is.add.or").ok()?;
    let and = builder.build_and(a, b, "is.add.and2").ok()?;
    builder.build_int_add(or, and, "is.add.res2").ok()
}

fn build_sub_xor_and_not<'ctx>(
    builder: &Builder<'ctx>,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let x = builder.build_xor(a, b, "is.sub.xor").ok()?;
    let not_a = builder.build_not(a, "is.sub.nota").ok()?;
    let and_nab = builder.build_and(not_a, b, "is.sub.and").ok()?;
    let shl = builder
        .build_left_shift(and_nab, const_one(and_nab.get_type()), "is.sub.shl")
        .ok()?;
    builder.build_int_sub(x, shl, "is.sub.res").ok()
}

fn build_sub_via_neg<'ctx>(
    builder: &Builder<'ctx>,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let neg_b = builder.build_int_neg(b, "is.sub.negb").ok()?;
    build_add_xor_and(builder, a, neg_b)
}

fn build_xor_or_sub_and<'ctx>(
    builder: &Builder<'ctx>,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let or = builder.build_or(a, b, "is.xor.or").ok()?;
    let and = builder.build_and(a, b, "is.xor.and").ok()?;
    builder.build_int_sub(or, and, "is.xor.res").ok()
}

fn build_xor_add_sub_and<'ctx>(
    builder: &Builder<'ctx>,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let sum = builder.build_int_add(a, b, "is.xor.sum").ok()?;
    let and = builder.build_and(a, b, "is.xor.and2").ok()?;
    let shl = builder
        .build_left_shift(and, const_one(and.get_type()), "is.xor.shl")
        .ok()?;
    builder.build_int_sub(sum, shl, "is.xor.res2").ok()
}

fn build_and_or_sub_xor<'ctx>(
    builder: &Builder<'ctx>,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let or = builder.build_or(a, b, "is.and.or").ok()?;
    let x = builder.build_xor(a, b, "is.and.xor").ok()?;
    builder.build_int_sub(or, x, "is.and.res").ok()
}

fn build_and_demorgan<'ctx>(
    builder: &Builder<'ctx>,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let na = builder.build_not(a, "is.and.na").ok()?;
    let nb = builder.build_not(b, "is.and.nb").ok()?;
    let or = builder.build_or(na, nb, "is.and.orn").ok()?;
    builder.build_not(or, "is.and.res2").ok()
}

fn build_or_and_add_xor<'ctx>(
    builder: &Builder<'ctx>,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let and = builder.build_and(a, b, "is.or.and").ok()?;
    let x = builder.build_xor(a, b, "is.or.xor").ok()?;
    builder.build_int_add(and, x, "is.or.res").ok()
}

fn build_or_demorgan<'ctx>(
    builder: &Builder<'ctx>,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let na = builder.build_not(a, "is.or.na").ok()?;
    let nb = builder.build_not(b, "is.or.nb").ok()?;
    let and = builder.build_and(na, nb, "is.or.andn").ok()?;
    builder.build_not(and, "is.or.res2").ok()
}

fn build_variant<'ctx>(
    builder: &Builder<'ctx>,
    variant: SubstVariant,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    match variant {
        SubstVariant::AddXorAnd => build_add_xor_and(builder, a, b),
        SubstVariant::AddOrAnd => build_add_or_and(builder, a, b),
        SubstVariant::SubXorAndNot => build_sub_xor_and_not(builder, a, b),
        SubstVariant::SubViaNeg => build_sub_via_neg(builder, a, b),
        SubstVariant::XorOrSubAnd => build_xor_or_sub_and(builder, a, b),
        SubstVariant::XorAddSubAnd => build_xor_add_sub_and(builder, a, b),
        SubstVariant::AndOrSubXor => build_and_or_sub_xor(builder, a, b),
        SubstVariant::AndDeMorgan => build_and_demorgan(builder, a, b),
        SubstVariant::OrAndAddXor => build_or_and_add_xor(builder, a, b),
        SubstVariant::OrDeMorgan => build_or_demorgan(builder, a, b),
    }
}

fn pick_and_build<'ctx>(
    builder: &Builder<'ctx>,
    kind: BinOpKind,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
    cfg: &InstructionSubstituteConfig,
) -> Option<IntValue<'ctx>> {
    let variants = variants_for_binop(kind);
    let total: u64 = variants
        .iter()
        .map(|v| u64::from(variant_weight(cfg, *v)))
        .sum();
    let chosen = if total == 0 {
        variants[random_range(0..variants.len())]
    } else {
        let mut roll = random_range(0..total);
        let mut chosen = *variants.last()?;
        for &variant in variants {
            let weight = u64::from(variant_weight(cfg, variant));
            if roll < weight {
                chosen = variant;
                break;
            }
            roll -= weight;
        }
        chosen
    };
    build_variant(builder, chosen, a, b)
}

fn build_icmp<'ctx>(
    builder: &Builder<'ctx>,
    pred: IntPredicate,
    a: IntValue<'ctx>,
    b: IntValue<'ctx>,
) -> Option<IntValue<'ctx>> {
    let x = builder.build_xor(a, b, "is.icmp.xor").ok()?;
    let zero = x.get_type().const_zero();
    let name = if pred == IntPredicate::EQ {
        "is.icmp.eq"
    } else {
        "is.icmp.ne"
    };
    builder.build_int_compare(pred, x, zero, name).ok()
}

#[derive(Debug, Clone, Copy)]
enum CandidateKind {
    Bin(BinOpKind),
    ICmp(IntPredicate),
}

#[derive(Debug, Clone, Copy)]
struct Candidate<'ctx> {
    inst: InstructionValue<'ctx>,
    kind: CandidateKind,
}

fn collect_binop_candidates<'ctx>(
    func: FunctionValue<'ctx>,
    cfg: &InstructionSubstituteConfig,
) -> Vec<Candidate<'ctx>> {
    let mut candidates = Vec::new();
    for bb in func.get_basic_blocks() {
        for inst in bb.get_instructions() {
            let raw = inst.as_value_ref();
            // SAFETY: inst 是当前基本块中仍存活的指令，raw 指向同一对象；
            // 此处只读取 opcode/类型/操作数，不修改 IR。
            let kind = unsafe {
                let opcode = LLVMGetInstructionOpcode(raw);
                if let Some(kind) = BinOpKind::from_opcode(opcode) {
                    let ty = LLVMTypeOf(raw);
                    if LLVMGetTypeKind(ty) != LLVMTypeKind::LLVMIntegerTypeKind
                        || (LLVMGetIntTypeWidth(ty) as usize) < cfg.min_bitwidth
                    {
                        None
                    } else {
                        Some(CandidateKind::Bin(kind))
                    }
                } else if opcode == LLVMOpcode::LLVMICmp {
                    let pred = match LLVMGetICmpPredicate(raw) {
                        LLVMIntPredicate::LLVMIntEQ => Some(IntPredicate::EQ),
                        LLVMIntPredicate::LLVMIntNE => Some(IntPredicate::NE),
                        _ => None,
                    };
                    let op0 = LLVMGetOperand(raw, 0);
                    if let Some(pred) = pred
                        && !op0.is_null()
                    {
                        let ty = LLVMTypeOf(op0);
                        if LLVMGetTypeKind(ty) != LLVMTypeKind::LLVMIntegerTypeKind
                            || (LLVMGetIntTypeWidth(ty) as usize) < cfg.min_bitwidth
                        {
                            None
                        } else {
                            Some(CandidateKind::ICmp(pred))
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(kind) = kind {
                candidates.push(Candidate { inst, kind });
            }
        }
    }
    candidates
}

fn substitute_bin_ops<'ctx>(
    builder: &Builder<'ctx>,
    func: FunctionValue<'ctx>,
    cfg: &InstructionSubstituteConfig,
) -> usize {
    let candidates = collect_binop_candidates(func, cfg);
    let mut replaced = 0usize;
    for cand in candidates {
        if random_range(0..100u32) >= u32::from(cfg.inst_pct) {
            continue;
        }
        let inst = cand.inst;
        let (Some(Operand::Value(a_raw)), Some(Operand::Value(b_raw))) =
            (inst.get_operand(0), inst.get_operand(1))
        else {
            continue;
        };
        let (BasicValueEnum::IntValue(a), BasicValueEnum::IntValue(b)) = (a_raw, b_raw) else {
            continue;
        };
        builder.position_before(&inst);
        let new_val = match cand.kind {
            CandidateKind::Bin(kind) => pick_and_build(builder, kind, a, b, cfg),
            CandidateKind::ICmp(pred) => build_icmp(builder, pred, a, b),
        };
        let Some(new_val) = new_val else {
            continue;
        };
        let old_ref = inst.as_value_ref();
        let new_ref = new_val.as_value_ref();
        // SAFETY: old_ref/new_ref 均为当前块内存活指令的 LLVMValueRef；
        // 只比较类型指针，不访问可能失效的内存。
        let same_type = unsafe { LLVMTypeOf(old_ref) == LLVMTypeOf(new_ref) };
        if !same_type {
            continue;
        }
        let old_name = inst
            .get_name()
            .and_then(|name| name.to_str().ok())
            .unwrap_or("")
            .to_owned();
        // SAFETY: new_val 是刚在原指令前插入且支配原指令的新值，类型已核对一致。
        unsafe { LLVMReplaceAllUsesWith(old_ref, new_ref) };
        inst.erase_from_basic_block();
        if !old_name.is_empty() {
            new_val.set_name(&old_name);
        }
        replaced += 1;
    }
    replaced
}

fn function_has_enum_attribute(func: FunctionValue<'_>, name: &str) -> bool {
    let kind = Attribute::get_named_enum_kind_id(name);
    func.get_enum_attribute(AttributeLoc::Function, kind)
        .is_some()
}

fn compute_reachable_blocks(func: FunctionValue<'_>) -> FxHashSet<LLVMBasicBlockRef> {
    let mut reachable = FxHashSet::default();
    let func_ref = func.as_value_ref();
    // SAFETY: func_ref 是当前模块中存活的函数；遍历其 CFG 后继只读 IR。
    unsafe {
        let entry = LLVMGetEntryBasicBlock(func_ref);
        if entry.is_null() {
            return reachable;
        }
        let mut stack = vec![entry];
        while let Some(bb) = stack.pop() {
            if !reachable.insert(bb) {
                continue;
            }
            let terminator = LLVMGetBasicBlockTerminator(bb);
            if terminator.is_null() {
                continue;
            }
            let count = LLVMGetNumSuccessors(terminator);
            for idx in 0..count {
                let succ = LLVMGetSuccessor(terminator, idx);
                if !succ.is_null() {
                    stack.push(succ);
                }
            }
        }
    }
    reachable
}

fn is_const_operand_safe_to_split(
    user_inst: InstructionValue<'_>,
    user_ref: LLVMValueRef,
    op_idx: u32,
    immarg_kind: u32,
) -> bool {
    // SAFETY: user_ref 是 user_inst 对应的存活指令，op_idx 在其操作数范围内。
    let opcode = unsafe { LLVMGetInstructionOpcode(user_ref) };
    match opcode {
        LLVMOpcode::LLVMSwitch
        | LLVMOpcode::LLVMAlloca
        | LLVMOpcode::LLVMLandingPad
        | LLVMOpcode::LLVMCatchPad
        | LLVMOpcode::LLVMCleanupPad
        | LLVMOpcode::LLVMCatchSwitch
        | LLVMOpcode::LLVMCatchRet
        | LLVMOpcode::LLVMCleanupRet
        | LLVMOpcode::LLVMIndirectBr => return false,
        LLVMOpcode::LLVMGetElementPtr => {
            if op_idx == 0 {
                return false;
            }
            return !user_inst.gep_index_is_struct(op_idx);
        }
        _ => {}
    }

    if user_inst.call_arg_count().is_some() {
        if user_inst.is_inline_asm_call() {
            return false;
        }
        if opcode == LLVMOpcode::LLVMCall {
            // SAFETY: user_ref 已确认是 CallInst。
            if unsafe { LLVMGetTailCallKind(user_ref) }
                == LLVMTailCallKind::LLVMTailCallKindMustTail
            {
                return false;
            }
        }
        if user_inst.is_bundle_operand(op_idx)
            || user_inst.is_callee_operand(op_idx)
            || !user_inst.is_arg_operand(op_idx)
        {
            return false;
        }
        // SAFETY: user_ref 是 CallBase；只读取被调值并判断是否为直接函数。
        let callee = unsafe { LLVMGetCalledValue(user_ref) };
        if !callee.is_null() && unsafe { !LLVMIsAFunction(callee).is_null() } {
            // SAFETY: callee 已确认是 Function 值，查询内建函数 ID。
            if unsafe { LLVMGetIntrinsicID(callee) } != 0 {
                return false;
            }
            // SAFETY: op_idx 是实参索引，查询调用点枚举属性 immarg。
            let attr = unsafe {
                LLVMGetCallSiteEnumAttribute(user_ref, op_idx as LLVMAttributeIndex, immarg_kind)
            };
            if !attr.is_null() {
                return false;
            }
        }
    }

    true
}

#[derive(Debug, Clone, Copy)]
struct ConstTarget {
    user: LLVMValueRef,
    op_idx: u32,
    const_ref: LLVMValueRef,
}

/// 在 `insert_inst` 前插入指令是否会切断 `musttail call` 与紧邻 `ret` 的相邻关系。
fn insertion_breaks_musttail(insert_inst: InstructionValue<'_>) -> bool {
    let raw = insert_inst.as_value_ref();
    // SAFETY: insert_inst 是当前函数中仍存活的指令，raw 指向同一对象；
    // 前一条指令指针仅在非空时读取，且仍属于同一基本块。
    unsafe {
        if LLVMGetInstructionOpcode(raw) != LLVMOpcode::LLVMRet {
            return false;
        }
        let prev = LLVMGetPreviousInstruction(raw);
        if prev.is_null() {
            return false;
        }
        LLVMGetInstructionOpcode(prev) == LLVMOpcode::LLVMCall
            && LLVMGetTailCallKind(prev) == LLVMTailCallKind::LLVMTailCallKindMustTail
    }
}

fn collect_const_targets(
    func: FunctionValue<'_>,
    reachable: &FxHashSet<LLVMBasicBlockRef>,
    cfg: &InstructionSubstituteConfig,
    immarg_kind: u32,
) -> Vec<ConstTarget> {
    let mut targets = Vec::new();
    for bb in func.get_basic_blocks() {
        if !reachable.contains(&bb.as_mut_ptr()) {
            continue;
        }
        for inst in bb.get_instructions() {
            let inst_ref = inst.as_value_ref();
            // SAFETY: inst 是当前可达块中仍存活的指令，操作数索引均来自
            // LLVMGetNumOperands 的范围；本段只读取 IR，不修改指令。
            unsafe {
                let num_ops = LLVMGetNumOperands(inst_ref);
                if num_ops <= 0 {
                    continue;
                }
                let opcode = LLVMGetInstructionOpcode(inst_ref);
                for idx in 0..num_ops as u32 {
                    let op_ref = LLVMGetOperand(inst_ref, idx);
                    if LLVMIsAConstantInt(op_ref).is_null() {
                        continue;
                    }
                    let ty = LLVMTypeOf(op_ref);
                    let width = LLVMGetIntTypeWidth(ty) as usize;
                    if width < cfg.min_bitwidth || width > 64 {
                        continue;
                    }
                    if !is_const_operand_safe_to_split(inst, inst_ref, idx, immarg_kind) {
                        continue;
                    }
                    if opcode == LLVMOpcode::LLVMPHI {
                        let Some((incoming_bb, _terminator)) =
                            get_phi_incoming_terminator(inst_ref, idx)
                        else {
                            continue;
                        };
                        if !reachable.contains(&incoming_bb) {
                            continue;
                        }
                    }
                    if random_range(0..100u32) >= u32::from(cfg.const_pct) {
                        continue;
                    }
                    targets.push(ConstTarget {
                        user: inst_ref,
                        op_idx: idx,
                        const_ref: op_ref,
                    });
                }
            }
        }
    }
    targets
}

fn get_or_create_noise_global<'ctx>(
    module: &Module<'ctx>,
    ctx: ContextRef<'ctx>,
) -> Result<GlobalValue<'ctx>, String> {
    if let Some(gv) = module.get_global(NOISE_GLOBAL_NAME) {
        let ty = gv.get_value_type();
        if ty.is_int_type() && ty.into_int_type().get_bit_width() == 64 {
            return Ok(gv);
        }
        return Err(format!(
            "已存在的全局量 {} 类型不是 i64，无法复用为噪音池",
            NOISE_GLOBAL_NAME
        ));
    }
    let i64_ty = ctx.i64_type();
    let gv = module.add_global(i64_ty, None, NOISE_GLOBAL_NAME);
    gv.set_linkage(Linkage::Internal);
    gv.set_alignment(8);
    let init = i64_ty.const_int(random::<u64>(), false);
    gv.set_initializer(&init);
    Ok(gv)
}

/// 单函数共享的噪音对：入口处一次 `volatile` 双 load，按需截断到目标位宽并缓存。
struct NoiseState<'ctx> {
    entry_insert: InstructionValue<'ctx>,
    raw: (IntValue<'ctx>, IntValue<'ctx>),
    by_width: FxHashMap<u32, (IntValue<'ctx>, IntValue<'ctx>)>,
}

impl<'ctx> NoiseState<'ctx> {
    fn create(
        func: FunctionValue<'ctx>,
        gv: GlobalValue<'ctx>,
        ctx: ContextRef<'ctx>,
        builder: &Builder<'ctx>,
    ) -> Option<Self> {
        let entry = func.get_first_basic_block()?;
        let insert_pt = entry.first_non_phi_or_dbg_or_alloca()?;
        let insert_ref = insert_pt.as_value_ref();
        // SAFETY: insert_pt 是入口块内仍存活的指令。
        let opcode = unsafe { LLVMGetInstructionOpcode(insert_ref) };
        if is_non_insertable_eh_opcode(opcode) {
            return None;
        }
        let i64_ty = ctx.i64_type();
        let ptr = gv.as_pointer_value();
        builder.position_before(&insert_pt);
        let n1 = builder
            .build_load(i64_ty, ptr, "is.noise1")
            .ok()?
            .into_int_value();
        let n2 = builder
            .build_load(i64_ty, ptr, "is.noise2")
            .ok()?
            .into_int_value();
        // SAFETY: n1/n2 是刚插入入口块的 load 指令，仍存活。
        unsafe {
            LLVMSetVolatile(n1.as_value_ref(), 1);
            LLVMSetAlignment(n1.as_value_ref(), 8);
            LLVMSetVolatile(n2.as_value_ref(), 1);
            LLVMSetAlignment(n2.as_value_ref(), 8);
        }
        Some(Self {
            entry_insert: insert_pt,
            raw: (n1, n2),
            by_width: FxHashMap::default(),
        })
    }

    fn pair_for(
        &mut self,
        builder: &Builder<'ctx>,
        target_ty: IntType<'ctx>,
    ) -> Option<(IntValue<'ctx>, IntValue<'ctx>)> {
        let width = target_ty.get_bit_width();
        if !(2..=64).contains(&width) {
            return None;
        }
        if width == 64 {
            return Some(self.raw);
        }
        if let Some(&pair) = self.by_width.get(&width) {
            return Some(pair);
        }
        builder.position_before(&self.entry_insert);
        let n1 = builder
            .build_int_truncate(self.raw.0, target_ty, "is.noise.trunc1")
            .ok()?;
        let n2 = builder
            .build_int_truncate(self.raw.1, target_ty, "is.noise.trunc2")
            .ok()?;
        self.by_width.insert(width, (n1, n2));
        Some((n1, n2))
    }
}

fn substitute_const_targets<'ctx>(
    builder: &Builder<'ctx>,
    func: FunctionValue<'ctx>,
    gv: GlobalValue<'ctx>,
    ctx: ContextRef<'ctx>,
    targets: &[ConstTarget],
    reachable: &FxHashSet<LLVMBasicBlockRef>,
) -> usize {
    if targets.is_empty() {
        return 0;
    }
    let Some(mut noise) = NoiseState::create(func, gv, ctx, builder) else {
        return 0;
    };
    let mut replaced = 0usize;
    for target in targets {
        // SAFETY: target.user 是本函数仍存活的指令，op_idx 是原合法操作数索引；
        // 前序常量替换只改写了各自操作数，未删除或移动任何指令。
        let (current_ref, opcode) = unsafe {
            (
                LLVMGetOperand(target.user, target.op_idx),
                LLVMGetInstructionOpcode(target.user),
            )
        };
        if current_ref != target.const_ref {
            continue;
        }
        if unsafe { LLVMIsAConstantInt(current_ref) }.is_null() {
            continue;
        }
        // SAFETY: current_ref 已由 LLVMIsAConstantInt 确认为整数常量值。
        let const_iv = unsafe { IntValue::new(current_ref) };
        let target_ty = const_iv.get_type();
        let width = target_ty.get_bit_width();
        if !(2..=64).contains(&width) {
            continue;
        }
        let Some((n1, n2)) = noise.pair_for(builder, target_ty) else {
            continue;
        };

        let insert_ref = if opcode == LLVMOpcode::LLVMPHI {
            // SAFETY: target.user 是 PHI，op_idx 为合法入边索引。
            let incoming = unsafe { get_phi_incoming_terminator(target.user, target.op_idx) };
            let Some((incoming_bb, terminator)) = incoming else {
                continue;
            };
            if !reachable.contains(&incoming_bb) || terminator.is_null() {
                continue;
            }
            terminator
        } else {
            target.user
        };
        // SAFETY: insert_ref 是本函数内仍存活的指令。
        let insert_inst = unsafe { InstructionValue::new(insert_ref) };
        if insertion_breaks_musttail(insert_inst) {
            continue;
        }
        builder.position_before(&insert_inst);
        let new_val = if random_range(0..2u32) == 0 {
            let step1 = builder.build_xor(const_iv, n1, "is.c.xor1").ok();
            step1.and_then(|v| builder.build_xor(v, n2, "is.c.xor2").ok())
        } else {
            let step1 = builder.build_int_add(const_iv, n1, "is.c.add1").ok();
            step1.and_then(|v| builder.build_int_sub(v, n2, "is.c.sub2").ok())
        };
        let Some(new_val) = new_val else {
            continue;
        };
        if new_val.get_type() != target_ty {
            continue;
        }
        // SAFETY: target.user 仍存活，op_idx 是其操作数索引；new_val 位于
        //插入点之前且支配该使用点（PHI 已下沉到前驱终结符之前）。
        unsafe {
            LLVMSetOperand(target.user, target.op_idx, new_val.as_value_ref());
        }
        replaced += 1;
    }
    replaced
}

struct PlannedFunction<'ctx> {
    func: FunctionValue<'ctx>,
    name: String,
    cfg: InstructionSubstituteConfig,
}

pub struct InstructionSubstitutePass;

impl ModulePass for InstructionSubstitutePass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.instruction_substitute;
        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        let inkwell_module = module.as_inkwell();
        let m = &*inkwell_module;
        let ctx = m.get_context();
        let immarg_kind = Attribute::get_named_enum_kind_id("immarg");

        let mut planned: Vec<PlannedFunction<'_>> = Vec::new();
        for func in m.get_functions() {
            let func_name = func.get_name().to_string_lossy().into_owned();
            if func.as_global_value().is_declaration() {
                pdebug!(tag, module, "函数 {} 跳过: 只有声明, 没有函数体", func_name);
                continue;
            }
            if func.count_basic_blocks() == 0 {
                pdebug!(tag, module, "函数 {} 跳过: 没有任何基本块", func_name);
                continue;
            }
            let inst_count: usize = func
                .get_basic_blocks()
                .iter()
                .map(|bb| bb.get_instructions().count())
                .sum();
            if inst_count > cfg.max_total_insts {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 指令总数 {} 超过上限 {}",
                    func_name,
                    inst_count,
                    cfg.max_total_insts
                );
                continue;
            }
            if function_has_enum_attribute(func, "naked") {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: naked 函数不可插入计算",
                    func_name
                );
                continue;
            }
            let effective_cfg = match CONFIG
                .target_func
                .decide_symbol(&FuncSymbol::new(&func_name), RULE_NAME)
            {
                TargetDecision::Skip => continue,
                TargetDecision::Explicit { config } => config
                    .and_then(PassRule::as_instruction_substitute)
                    .map_or_else(|| cfg.clone(), |rule| rule.resolve(cfg)),
                TargetDecision::Abstain => {
                    if random_range(1..=100u8) > cfg.other_pct {
                        pdebug!(
                            tag,
                            module,
                            "函数 {} 跳过: 未命中随机混淆概率 (当前配置 other_pct={}%)",
                            func_name,
                            cfg.other_pct
                        );
                        continue;
                    }
                    cfg.clone()
                }
            };
            planned.push(PlannedFunction {
                func,
                name: func_name,
                cfg: effective_cfg,
            });
        }

        if planned.is_empty() {
            pdebug!(tag, module, "当前模块没有可处理的函数。");
            return PreservedAnalyses::All;
        }

        let builder = ctx.create_builder();
        let mut noise_gv: Option<GlobalValue<'_>> = None;
        let mut noise_unavailable = false;
        let mut any_modified = false;
        let mut modified_functions = 0usize;
        let mut total_binops = 0usize;
        let mut total_consts = 0usize;

        for planned in &planned {
            let func = planned.func;
            let func_cfg = &planned.cfg;
            let bin_replaced = substitute_bin_ops(&builder, func, func_cfg);
            let reachable = compute_reachable_blocks(func);
            let targets = collect_const_targets(func, &reachable, func_cfg, immarg_kind);
            let mut const_replaced = 0usize;
            if !targets.is_empty() && !noise_unavailable {
                if noise_gv.is_none() {
                    match get_or_create_noise_global(m, ctx) {
                        Ok(gv) => noise_gv = Some(gv),
                        Err(err) => {
                            perror!(tag, module, "创建噪音池失败: {}", err);
                            noise_unavailable = true;
                        }
                    }
                }
                if let Some(gv) = noise_gv {
                    const_replaced =
                        substitute_const_targets(&builder, func, gv, ctx, &targets, &reachable);
                }
            }
            if bin_replaced > 0 || const_replaced > 0 {
                any_modified = true;
                modified_functions += 1;
                total_binops += bin_replaced;
                total_consts += const_replaced;
                pinfo!(
                    tag,
                    module,
                    "函数 {} 完成指令替换: {} 条二元/比较运算, {} 个常量",
                    planned.name,
                    bin_replaced,
                    const_replaced
                );
            } else {
                pdebug!(tag, module, "函数 {} 未发生任何指令替换", planned.name);
            }
        }

        if any_modified {
            pinfo!(
                tag,
                module,
                "指令替换完成: {} 个函数, {} 条二元/比较运算, {} 个常量",
                modified_functions,
                total_binops,
                total_consts
            );
            PreservedAnalyses::None
        } else {
            PreservedAnalyses::All
        }
    }
}
