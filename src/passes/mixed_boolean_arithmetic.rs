// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/mixed_boolean_arithmetic.rs

//! 纯 MBA 指令替换：按 `inst_pct` 抽样整数标量/向量二元运算、eq/ne 比较与
//! `select`；二元运算在同一 opcode 的 MBA 变体中随机选择，`icmp eq/ne` 归一为
//! `(a ^ b) == 0/!= 0`，`select c, a, b` 展开为 `b ^ ((a ^ b) & sext(c))`。
//! 函数选择复用 `target_func`（规则键 `mixed_boolean_arithmetic`），
//! 配置见 `[mixed_boolean_arithmetic]`。

use lib_unknown::rand::core::random_range;
use llvm_pass::inkwell::IntPredicate;
use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::builder::Builder;
use llvm_pass::inkwell::values::{
    AsValueRef, BasicValue, BasicValueEnum, FunctionValue, InstructionValue, IntMathValue,
    IntValue, Operand, ScalableVectorValue, VectorValue,
};
use llvm_pass::llvm_sys::core::{
    LLVMBuildFreeze, LLVMGetElementType, LLVMGetICmpPredicate, LLVMGetICmpSameSign,
    LLVMGetInstructionOpcode, LLVMGetIntTypeWidth, LLVMGetIsDisjoint, LLVMGetNSW, LLVMGetNUW,
    LLVMGetOperand, LLVMGetTypeKind, LLVMIsAConstantFP, LLVMIsAConstantInt,
    LLVMIsAConstantPointerNull, LLVMIsAGlobalValue, LLVMReplaceAllUsesWith, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::LLVMValueRef;
use llvm_pass::llvm_sys::{LLVMIntPredicate, LLVMOpcode, LLVMTypeKind};
use llvm_pass::{InstructionExt, ModulePass, ModuleRef, PreservedAnalyses};

use crate::utils::conf::CONFIG;
use crate::utils::conf::mixed_boolean_arithmetic::MixedBooleanArithmeticConfig;
use crate::utils::conf::target_func::{FuncSymbol, PassRule, TargetDecision};
use crate::{pdebug, pinfo};

pub const PASS_NAME: &str = "MixedBooleanArithmetic";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "mixed_boolean_arithmetic";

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

/// 标量整数与整数向量共用的 MBA 构建能力。
trait MbaIntValue<'ctx>: IntMathValue<'ctx> + Copy {
    fn zero_like(self) -> Self;

    fn self_type(self) -> Self::BaseType;

    fn freeze_if_needed(self, builder: &Builder<'ctx>, name: &str) -> Option<Self>;

    fn compare_into_basic(
        builder: &Builder<'ctx>,
        pred: IntPredicate,
        lhs: Self,
        rhs: Self,
        name: &str,
    ) -> Option<BasicValueEnum<'ctx>>;
}

macro_rules! impl_mba_int_value {
    ($value:ident) => {
        impl<'ctx> MbaIntValue<'ctx> for $value<'ctx> {
            fn zero_like(self) -> Self {
                self.get_type().const_zero()
            }

            fn self_type(self) -> Self::BaseType {
                self.get_type()
            }

            fn freeze_if_needed(self, builder: &Builder<'ctx>, name: &str) -> Option<Self> {
                let raw = self.as_value_ref();
                // 仅确定无 undef/poison 的叶子常量（整数字面量、浮点字面量、全局/函数地址、
                // 空指针）可跳过；字面/派生 undef、poison、ConstantExpr、可能含 undef 的
                // 向量/聚合常量以及所有运行期 SSA 值都无条件 freeze（对已定义值恒等，
                // 对 undef/poison 是合法精化），避免 MBA 展开重复求值。
                // SAFETY: raw 是当前函数中的有效操作数；以下查询均为只读判断值类别。
                let skip_freeze = unsafe {
                    !LLVMIsAConstantInt(raw).is_null()
                        || !LLVMIsAConstantFP(raw).is_null()
                        || !LLVMIsAGlobalValue(raw).is_null()
                        || !LLVMIsAConstantPointerNull(raw).is_null()
                };
                if skip_freeze {
                    return Some(self);
                }
                let c_name = std::ffi::CString::new(name).ok()?;
                // SAFETY: builder 已定位在原候选指令之前，LLVMBuildFreeze 在当前块
                // 插入一条 freeze 指令；冻结果与原操作数类型一致。
                let frozen = unsafe { LLVMBuildFreeze(builder.as_mut_ptr(), raw, c_name.as_ptr()) };
                if frozen.is_null() {
                    None
                } else {
                    Some(unsafe { <$value<'ctx>>::new(frozen) })
                }
            }

            fn compare_into_basic(
                builder: &Builder<'ctx>,
                pred: IntPredicate,
                lhs: Self,
                rhs: Self,
                name: &str,
            ) -> Option<BasicValueEnum<'ctx>> {
                builder
                    .build_int_compare(pred, lhs, rhs, name)
                    .ok()
                    .map(|value| value.as_basic_value_enum())
            }
        }
    };
}

impl_mba_int_value!(IntValue);
impl_mba_int_value!(VectorValue);
impl_mba_int_value!(ScalableVectorValue);

/// 标量、固定宽度向量与可扩展向量统一包装。
///
/// 所有 MBA 公式只实现一份，按具体值类型单态化；向量保持按 lane 并行展开。
#[derive(Debug, Clone, Copy)]
enum MbaValue<'ctx> {
    Scalar(IntValue<'ctx>),
    Vector(VectorValue<'ctx>),
    ScalableVector(ScalableVectorValue<'ctx>),
}

impl<'ctx> MbaValue<'ctx> {
    fn from_basic(value: BasicValueEnum<'ctx>) -> Option<Self> {
        match value {
            BasicValueEnum::IntValue(value) => Some(Self::Scalar(value)),
            BasicValueEnum::VectorValue(value) => Some(Self::Vector(value)),
            BasicValueEnum::ScalableVectorValue(value) => Some(Self::ScalableVector(value)),
            _ => None,
        }
    }

    fn into_basic(self) -> BasicValueEnum<'ctx> {
        match self {
            Self::Scalar(value) => value.as_basic_value_enum(),
            Self::Vector(value) => value.as_basic_value_enum(),
            Self::ScalableVector(value) => value.as_basic_value_enum(),
        }
    }

    fn freeze_if_needed(self, builder: &Builder<'ctx>, name: &str) -> Option<Self> {
        match self {
            Self::Scalar(value) => value.freeze_if_needed(builder, name).map(Self::Scalar),
            Self::Vector(value) => value.freeze_if_needed(builder, name).map(Self::Vector),
            Self::ScalableVector(value) => value
                .freeze_if_needed(builder, name)
                .map(Self::ScalableVector),
        }
    }
}

fn build_twice<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    value: T,
    name: &str,
) -> Option<T> {
    // x << 1 == x + x (mod 2^n)，避免为向量构造 splat 常量。
    builder.build_int_add(value, value, name).ok()
}

fn build_add_xor_and<'ctx, T: MbaIntValue<'ctx>>(builder: &Builder<'ctx>, a: T, b: T) -> Option<T> {
    let x = builder.build_xor(a, b, "mba.add.xor").ok()?;
    let and_ab = builder.build_and(a, b, "mba.add.and").ok()?;
    let twice = build_twice(builder, and_ab, "mba.add.twice")?;
    builder.build_int_add(x, twice, "mba.add.res").ok()
}

fn build_add_or_and<'ctx, T: MbaIntValue<'ctx>>(builder: &Builder<'ctx>, a: T, b: T) -> Option<T> {
    let or = builder.build_or(a, b, "mba.add.or").ok()?;
    let and = builder.build_and(a, b, "mba.add.and2").ok()?;
    builder.build_int_add(or, and, "mba.add.res2").ok()
}

fn build_sub_xor_and_not<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    a: T,
    b: T,
) -> Option<T> {
    let x = builder.build_xor(a, b, "mba.sub.xor").ok()?;
    let not_a = builder.build_not(a, "mba.sub.nota").ok()?;
    let and_nab = builder.build_and(not_a, b, "mba.sub.and").ok()?;
    let twice = build_twice(builder, and_nab, "mba.sub.twice")?;
    builder.build_int_sub(x, twice, "mba.sub.res").ok()
}

fn build_sub_via_neg<'ctx, T: MbaIntValue<'ctx>>(builder: &Builder<'ctx>, a: T, b: T) -> Option<T> {
    let neg_b = builder.build_int_neg(b, "mba.sub.negb").ok()?;
    pick_and_build(builder, BinOpKind::Add, a, neg_b)
}

fn build_xor_or_sub_and<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    a: T,
    b: T,
) -> Option<T> {
    let or = builder.build_or(a, b, "mba.xor.or").ok()?;
    let and = builder.build_and(a, b, "mba.xor.and").ok()?;
    builder.build_int_sub(or, and, "mba.xor.res").ok()
}

fn build_xor_add_sub_and<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    a: T,
    b: T,
) -> Option<T> {
    let sum = builder.build_int_add(a, b, "mba.xor.sum").ok()?;
    let and = builder.build_and(a, b, "mba.xor.and2").ok()?;
    let twice = build_twice(builder, and, "mba.xor.twice")?;
    builder.build_int_sub(sum, twice, "mba.xor.res2").ok()
}

fn build_and_or_sub_xor<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    a: T,
    b: T,
) -> Option<T> {
    let or = builder.build_or(a, b, "mba.and.or").ok()?;
    let x = builder.build_xor(a, b, "mba.and.xor").ok()?;
    builder.build_int_sub(or, x, "mba.and.res").ok()
}

fn build_and_demorgan<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    a: T,
    b: T,
) -> Option<T> {
    let na = builder.build_not(a, "mba.and.na").ok()?;
    let nb = builder.build_not(b, "mba.and.nb").ok()?;
    let or = builder.build_or(na, nb, "mba.and.orn").ok()?;
    builder.build_not(or, "mba.and.res2").ok()
}

fn build_or_and_add_xor<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    a: T,
    b: T,
) -> Option<T> {
    let and = builder.build_and(a, b, "mba.or.and").ok()?;
    let x = builder.build_xor(a, b, "mba.or.xor").ok()?;
    builder.build_int_add(and, x, "mba.or.res").ok()
}

fn build_or_demorgan<'ctx, T: MbaIntValue<'ctx>>(builder: &Builder<'ctx>, a: T, b: T) -> Option<T> {
    let na = builder.build_not(a, "mba.or.na").ok()?;
    let nb = builder.build_not(b, "mba.or.nb").ok()?;
    let and = builder.build_and(na, nb, "mba.or.andn").ok()?;
    builder.build_not(and, "mba.or.res2").ok()
}

fn build_variant<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    variant: SubstVariant,
    a: T,
    b: T,
) -> Option<T> {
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

fn pick_and_build<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    kind: BinOpKind,
    a: T,
    b: T,
) -> Option<T> {
    let variants = variants_for_binop(kind);
    let chosen = variants[random_range(0..variants.len())];
    build_variant(builder, chosen, a, b)
}

fn build_variant_for_value<'ctx>(
    builder: &Builder<'ctx>,
    variant: SubstVariant,
    a: MbaValue<'ctx>,
    b: MbaValue<'ctx>,
) -> Option<MbaValue<'ctx>> {
    match (a, b) {
        (MbaValue::Scalar(a), MbaValue::Scalar(b)) => {
            build_variant(builder, variant, a, b).map(MbaValue::Scalar)
        }
        (MbaValue::Vector(a), MbaValue::Vector(b)) => {
            build_variant(builder, variant, a, b).map(MbaValue::Vector)
        }
        (MbaValue::ScalableVector(a), MbaValue::ScalableVector(b)) => {
            build_variant(builder, variant, a, b).map(MbaValue::ScalableVector)
        }
        _ => None,
    }
}

fn pick_and_build_value<'ctx>(
    builder: &Builder<'ctx>,
    kind: BinOpKind,
    a: MbaValue<'ctx>,
    b: MbaValue<'ctx>,
) -> Option<MbaValue<'ctx>> {
    let variants = variants_for_binop(kind);
    let chosen = variants[random_range(0..variants.len())];
    build_variant_for_value(builder, chosen, a, b)
}

fn build_icmp<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    pred: IntPredicate,
    a: T,
    b: T,
) -> Option<BasicValueEnum<'ctx>> {
    let x = builder.build_xor(a, b, "mba.icmp.xor").ok()?;
    let zero = x.zero_like();
    let name = if pred == IntPredicate::EQ {
        "mba.icmp.eq"
    } else {
        "mba.icmp.ne"
    };
    T::compare_into_basic(builder, pred, x, zero, name)
}

fn build_icmp_value<'ctx>(
    builder: &Builder<'ctx>,
    pred: IntPredicate,
    a: MbaValue<'ctx>,
    b: MbaValue<'ctx>,
) -> Option<MbaValue<'ctx>> {
    let result = match (a, b) {
        (MbaValue::Scalar(a), MbaValue::Scalar(b)) => build_icmp(builder, pred, a, b)?,
        (MbaValue::Vector(a), MbaValue::Vector(b)) => build_icmp(builder, pred, a, b)?,
        (MbaValue::ScalableVector(a), MbaValue::ScalableVector(b)) => {
            build_icmp(builder, pred, a, b)?
        }
        _ => return None,
    };
    MbaValue::from_basic(result)
}

fn build_select_mask<'ctx, T: MbaIntValue<'ctx>>(
    builder: &Builder<'ctx>,
    cond: T,
    a: T,
    b: T,
) -> Option<T> {
    // sext i1 mask 到值位宽后按位选择：c ? a : b == b ^ ((a ^ b) & sext(c))。
    let mask = builder
        .build_int_s_extend(cond, a.self_type(), "mba.select.mask")
        .ok()?;
    let x = builder.build_xor(a, b, "mba.select.xor").ok()?;
    let and = builder.build_and(x, mask, "mba.select.and").ok()?;
    builder.build_xor(b, and, "mba.select.res").ok()
}

fn build_select_value<'ctx>(
    builder: &Builder<'ctx>,
    cond: MbaValue<'ctx>,
    a: MbaValue<'ctx>,
    b: MbaValue<'ctx>,
) -> Option<MbaValue<'ctx>> {
    match (cond, a, b) {
        (MbaValue::Scalar(c), MbaValue::Scalar(a), MbaValue::Scalar(b)) => {
            build_select_mask(builder, c, a, b).map(MbaValue::Scalar)
        }
        (MbaValue::Vector(c), MbaValue::Vector(a), MbaValue::Vector(b)) => {
            build_select_mask(builder, c, a, b).map(MbaValue::Vector)
        }
        (MbaValue::ScalableVector(c), MbaValue::ScalableVector(a), MbaValue::ScalableVector(b)) => {
            build_select_mask(builder, c, a, b).map(MbaValue::ScalableVector)
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
enum CandidateKind {
    Bin(BinOpKind),
    ICmp(IntPredicate),
    Select,
}

#[derive(Debug, Clone, Copy)]
struct Candidate<'ctx> {
    inst: InstructionValue<'ctx>,
    kind: CandidateKind,
}

/// 返回当前配置下是否应因语义约束标志跳过该指令。
///
/// `poison_refinement_enabled = true` 时，带 `nsw`/`nuw` 的 `add`/`sub` 与带
/// `disjoint` 的 `or` 会被无 flag 的包裹算术等价表达式替换：这是合法的 LLVM
/// 语义精化（Refinement），将可能产生的 poison 精化为确定值。`icmp samesign`
/// 不在此开关范围内，始终保持跳过。
#[inline]
fn has_blocked_flags(
    raw: LLVMValueRef,
    opcode: LLVMOpcode,
    cfg: &MixedBooleanArithmeticConfig,
) -> bool {
    // SAFETY: raw 是当前基本块中仍存活的指令；以下 getter 仅对对应 opcode 调用。
    unsafe {
        match opcode {
            LLVMOpcode::LLVMAdd | LLVMOpcode::LLVMSub => {
                !cfg.poison_refinement_enabled && (LLVMGetNUW(raw) != 0 || LLVMGetNSW(raw) != 0)
            }
            LLVMOpcode::LLVMOr => !cfg.poison_refinement_enabled && LLVMGetIsDisjoint(raw) != 0,
            LLVMOpcode::LLVMICmp => LLVMGetICmpSameSign(raw) != 0,
            _ => false,
        }
    }
}

/// 检查值类型是否为允许参与 MBA 的标量整数或整数向量。
///
/// 所有整数位宽均参与；`simd_enabled = false` 时向量一律跳过。
fn is_eligible_integer_value(raw: LLVMValueRef, cfg: &MixedBooleanArithmeticConfig) -> bool {
    // SAFETY: raw 是当前基本块/操作数中的有效 LLVM 值；此处只读取类型信息。
    unsafe {
        let ty = LLVMTypeOf(raw);
        let is_simd = match LLVMGetTypeKind(ty) {
            LLVMTypeKind::LLVMIntegerTypeKind => false,
            LLVMTypeKind::LLVMVectorTypeKind | LLVMTypeKind::LLVMScalableVectorTypeKind => {
                let elem_ty = LLVMGetElementType(ty);
                if elem_ty.is_null()
                    || LLVMGetTypeKind(elem_ty) != LLVMTypeKind::LLVMIntegerTypeKind
                {
                    return false;
                }
                true
            }
            _ => return false,
        };
        !is_simd || cfg.simd_enabled
    }
}

/// 判断值是否为 `i1` 标量或 `i1` 元素向量（`select` 条件）。
fn is_mask_value(raw: LLVMValueRef) -> bool {
    // SAFETY: raw 是当前基本块中的有效 LLVM 值；只读取类型信息。
    unsafe {
        let ty = LLVMTypeOf(raw);
        match LLVMGetTypeKind(ty) {
            LLVMTypeKind::LLVMIntegerTypeKind => LLVMGetIntTypeWidth(ty) == 1,
            LLVMTypeKind::LLVMVectorTypeKind | LLVMTypeKind::LLVMScalableVectorTypeKind => {
                let elem_ty = LLVMGetElementType(ty);
                !elem_ty.is_null()
                    && LLVMGetTypeKind(elem_ty) == LLVMTypeKind::LLVMIntegerTypeKind
                    && LLVMGetIntTypeWidth(elem_ty) == 1
            }
            _ => false,
        }
    }
}

fn collect_binop_candidates<'ctx>(
    func: FunctionValue<'ctx>,
    cfg: &MixedBooleanArithmeticConfig,
) -> Vec<Candidate<'ctx>> {
    let mut candidates = Vec::new();
    for bb in func.get_basic_blocks() {
        for inst in bb.get_instructions() {
            let raw = inst.as_value_ref();
            // SAFETY: inst 是当前基本块中仍存活的指令，raw 指向同一对象；
            // 此处只读取 opcode/类型/操作数，不修改 IR。
            let kind = unsafe {
                let opcode = LLVMGetInstructionOpcode(raw);
                if matches!(
                    opcode,
                    LLVMOpcode::LLVMAdd
                        | LLVMOpcode::LLVMSub
                        | LLVMOpcode::LLVMOr
                        | LLVMOpcode::LLVMICmp
                ) && has_blocked_flags(raw, opcode, cfg)
                {
                    None
                } else if let Some(kind) = BinOpKind::from_opcode(opcode) {
                    if !is_eligible_integer_value(raw, cfg) {
                        None
                    } else {
                        Some(CandidateKind::Bin(kind))
                    }
                } else if opcode == LLVMOpcode::LLVMSelect {
                    let cond = LLVMGetOperand(raw, 0);
                    if !cond.is_null() && is_mask_value(cond) && is_eligible_integer_value(raw, cfg)
                    {
                        Some(CandidateKind::Select)
                    } else {
                        None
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
                        if !is_eligible_integer_value(op0, cfg) {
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

/// 返回 `(完整替换数量, 是否写过任何临时/展开指令)`；后者用于失败路径正确返回
/// `PreservedAnalyses::None`（freeze 或半成品 MBA 指令可能已插入块内）。
fn substitute_bin_ops<'ctx>(
    builder: &Builder<'ctx>,
    func: FunctionValue<'ctx>,
    cfg: &MixedBooleanArithmeticConfig,
) -> (usize, bool) {
    let candidates = collect_binop_candidates(func, cfg);
    let mut replaced = 0usize;
    let mut touched = false;
    for cand in candidates {
        if replaced >= cfg.max_replaced_insts {
            break;
        }
        if random_range(0..100u32) >= u32::from(cfg.inst_pct) {
            continue;
        }
        let inst = cand.inst;
        // select 的第 0 个操作数是 i1 掩码，其余候选从操作数 0/1 取两个整数。
        let (cond_op, a_op, b_op) = match cand.kind {
            CandidateKind::Select => (
                inst.get_operand(0),
                inst.get_operand(1),
                inst.get_operand(2),
            ),
            _ => (None, inst.get_operand(0), inst.get_operand(1)),
        };
        let (Some(Operand::Value(a_raw)), Some(Operand::Value(b_raw))) = (a_op, b_op) else {
            continue;
        };
        let (Some(a), Some(b)) = (MbaValue::from_basic(a_raw), MbaValue::from_basic(b_raw)) else {
            continue;
        };
        builder.position_before(&inst);
        // 在 freeze/展开可能写入指令前先标记 touched，避免失败分支遗留指令却报告未修改。
        touched = true;
        let debug_location = inst.get_debug_location();
        if let Some(location) = debug_location {
            builder.set_current_debug_location(location);
        }
        // 仅对原始 a、b 各冻结一次，后续整个 MBA 展开图共享冻结后的 SSA 值，
        // 避免 undef 在展开表达式中被多次独立求值。
        let frozen = (
            a.freeze_if_needed(builder, "mba.freeze.a"),
            b.freeze_if_needed(builder, "mba.freeze.b"),
        );
        let new_val = match frozen {
            (Some(a), Some(b)) => match cand.kind {
                CandidateKind::Bin(kind) => pick_and_build_value(builder, kind, a, b),
                CandidateKind::ICmp(pred) => build_icmp_value(builder, pred, a, b),
                CandidateKind::Select => match cond_op {
                    Some(Operand::Value(c_raw)) => MbaValue::from_basic(c_raw)
                        .and_then(|c| c.freeze_if_needed(builder, "mba.freeze.c"))
                        .and_then(|c| build_select_value(builder, c, a, b)),
                    _ => None,
                },
            },
            _ => None,
        };
        if debug_location.is_some() {
            builder.unset_current_debug_location();
        }
        let Some(new_val) = new_val else {
            continue;
        };
        let new_val = new_val.into_basic();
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
    (replaced, touched)
}

fn function_has_enum_attribute(func: FunctionValue<'_>, name: &str) -> bool {
    let kind = Attribute::get_named_enum_kind_id(name);
    func.get_enum_attribute(AttributeLoc::Function, kind)
        .is_some()
}

struct PlannedFunction<'ctx> {
    func: FunctionValue<'ctx>,
    name: String,
    cfg: MixedBooleanArithmeticConfig,
}

pub struct MixedBooleanArithmeticPass;

impl ModulePass for MixedBooleanArithmeticPass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.mixed_boolean_arithmetic;
        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        let inkwell_module = module.as_inkwell();
        let m = &*inkwell_module;
        let ctx = m.get_context();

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
            if function_has_enum_attribute(func, "naked") {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: naked 函数不可插入计算",
                    func_name
                );
                continue;
            }
            let inst_count: usize = func
                .get_basic_blocks()
                .iter()
                .map(|bb| bb.get_instructions().count())
                .sum();
            let explicit_cfg = match CONFIG
                .target_func
                .decide_symbol(&FuncSymbol::new(&func_name), RULE_NAME)
            {
                TargetDecision::Skip => continue,
                TargetDecision::Explicit { config } => Some(
                    config
                        .and_then(PassRule::as_mixed_boolean_arithmetic)
                        .map_or_else(|| cfg.clone(), |rule| rule.resolve(cfg)),
                ),
                TargetDecision::Abstain => None,
            };
            let skip_limit = explicit_cfg
                .as_ref()
                .map_or(cfg.skip_total_insts, |resolved| resolved.skip_total_insts);
            if inst_count > skip_limit {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 指令总数 {} 超过上限 {}",
                    func_name,
                    inst_count,
                    skip_limit
                );
                continue;
            }
            let effective_cfg = match explicit_cfg {
                Some(resolved) => resolved,
                None => {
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
        let mut any_modified = false;
        let mut modified_functions = 0usize;
        let mut total_binops = 0usize;

        for planned in &planned {
            let func = planned.func;
            let func_cfg = &planned.cfg;
            let (bin_replaced, touched) = substitute_bin_ops(&builder, func, func_cfg);
            if touched {
                any_modified = true;
            }
            if bin_replaced > 0 {
                any_modified = true;
                modified_functions += 1;
                total_binops += bin_replaced;
                pinfo!(
                    tag,
                    module,
                    "函数 {} 完成 MBA 指令替换: {} 条二元/比较运算",
                    planned.name,
                    bin_replaced
                );
            } else {
                pdebug!(tag, module, "函数 {} 未发生任何 MBA 指令替换", planned.name);
            }
        }

        if any_modified {
            pinfo!(
                tag,
                module,
                "MBA 指令替换完成: {} 个函数, {} 条二元/比较运算",
                modified_functions,
                total_binops
            );
            PreservedAnalyses::None
        } else {
            PreservedAnalyses::All
        }
    }
}
