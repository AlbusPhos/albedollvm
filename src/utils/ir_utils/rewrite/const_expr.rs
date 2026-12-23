// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rewrite/const_expr.rs

//! `ConstantExpr` 用户发现与运行期叶子物化。

use std::ffi::c_uint;

use llvm_pass::llvm_sys::LLVMOpcode;
use llvm_pass::llvm_sys::core::{
    LLVMBuildAdd, LLVMBuildAddrSpaceCast, LLVMBuildBitCast, LLVMBuildGEP2, LLVMBuildInBoundsGEP2,
    LLVMBuildIntToPtr, LLVMBuildPtrToInt, LLVMBuildSub, LLVMBuildTrunc, LLVMGetConstOpcode,
    LLVMGetGEPSourceElementType, LLVMGetNumOperands, LLVMGetOperand,
    LLVMInstructionEraseFromParent, LLVMIsAConstantExpr, LLVMIsAInstruction, LLVMIsInBounds,
    LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::{LLVMBuilderRef, LLVMValueRef};
use rustc_hash::FxHashSet;

use super::use_list::for_each_user;
use crate::pdebug;

const TAG: &str = "CONST_EXPR";

/// 单次搜索或单次物化允许访问的最大节点数。
///
/// 常量表达式被 LLVM 唯一化后是 DAG，用节点预算而非递归深度限制，既能阻止
/// 共享子树被指数级重复展开，也允许合法的深层线性链（如嵌套 GEP 数组下标）。
/// 搜索与物化各自持有预算：搜索耗尽不得伪装成“不引用目标”。
const MAX_CONST_EXPR_NODES: usize = 32;

/// 节点预算：每次访问常量表达式或其操作数消耗一个节点。
struct NodeBudget {
    remaining: usize,
}

impl NodeBudget {
    #[inline]
    fn new(consumed: usize) -> Self {
        Self {
            remaining: MAX_CONST_EXPR_NODES.saturating_sub(consumed),
        }
    }

    #[inline]
    fn consume(&mut self) -> bool {
        if self.remaining == 0 {
            false
        } else {
            self.remaining -= 1;
            true
        }
    }
}

/// 只读探测结果。预算耗尽与“不引用目标”必须区分，否则调用方会保留原操作数。
enum TargetProbe {
    Uses,
    Misses,
    Exhausted,
}

/// 常量表达式是否直接或间接引用目标。
///
/// 预算耗尽返回 `Exhausted`，不得返回 `Misses`。
unsafe fn probe_const_expr_target(
    expr: LLVMValueRef,
    target: LLVMValueRef,
    budget: &mut NodeBudget,
) -> TargetProbe {
    if expr.is_null() {
        return TargetProbe::Misses;
    }
    if !budget.consume() {
        return TargetProbe::Exhausted;
    }
    if expr == target {
        return TargetProbe::Uses;
    }
    unsafe {
        if LLVMIsAConstantExpr(expr).is_null() {
            return TargetProbe::Misses;
        }
        let num_ops = LLVMGetNumOperands(expr);
        for i in 0..num_ops {
            let op = LLVMGetOperand(expr, i as c_uint);
            if op == target {
                return TargetProbe::Uses;
            }
            match probe_const_expr_target(op, target, budget) {
                TargetProbe::Uses => return TargetProbe::Uses,
                TargetProbe::Exhausted => return TargetProbe::Exhausted,
                TargetProbe::Misses => {}
            }
        }
        TargetProbe::Misses
    }
}

/// 逆序删除本次物化已插入、但最终不能提交的指令。
///
/// 后插入的父指令使用先插入的子指令；LLVM 不允许删除仍有使用者的指令。
unsafe fn erase_inserted(inserted: &[LLVMValueRef]) {
    for &inst in inserted.iter().rev() {
        // SAFETY: inst 是本次物化在当前 builder 插入点创建的指令，仍挂在基本块上；
        // 逆序删除保证它已经没有仍留在列表中的使用者。叶子运行期值不在此列表中。
        unsafe { LLVMInstructionEraseFromParent(inst) }
    }
}

unsafe fn record_inserted(inserted: &mut Vec<LLVMValueRef>, value: LLVMValueRef) {
    if !value.is_null() && unsafe { !LLVMIsAInstruction(value).is_null() } {
        inserted.push(value);
    }
}

/// 按 ConstantExpr 的操作码在当前 builder 位置构建对应普通指令。
unsafe fn build_const_expr_inst(
    raw_builder: LLVMBuilderRef,
    expr: LLVMValueRef,
    materialized_ops: Vec<LLVMValueRef>,
) -> Option<LLVMValueRef> {
    unsafe {
        let dest_ty = LLVMTypeOf(expr);
        let empty_name = c"".as_ptr();
        let inst = match LLVMGetConstOpcode(expr) {
            LLVMOpcode::LLVMGetElementPtr => {
                if materialized_ops.is_empty() {
                    return None;
                }
                let src_ty = LLVMGetGEPSourceElementType(expr);
                let ptr_op = materialized_ops[0];
                let mut indices = materialized_ops[1..].to_vec();
                if LLVMIsInBounds(expr) != 0 {
                    LLVMBuildInBoundsGEP2(
                        raw_builder,
                        src_ty,
                        ptr_op,
                        indices.as_mut_ptr(),
                        indices.len() as c_uint,
                        empty_name,
                    )
                } else {
                    LLVMBuildGEP2(
                        raw_builder,
                        src_ty,
                        ptr_op,
                        indices.as_mut_ptr(),
                        indices.len() as c_uint,
                        empty_name,
                    )
                }
            }
            LLVMOpcode::LLVMBitCast => {
                LLVMBuildBitCast(raw_builder, *materialized_ops.first()?, dest_ty, empty_name)
            }
            LLVMOpcode::LLVMPtrToInt => {
                LLVMBuildPtrToInt(raw_builder, *materialized_ops.first()?, dest_ty, empty_name)
            }
            LLVMOpcode::LLVMIntToPtr => {
                LLVMBuildIntToPtr(raw_builder, *materialized_ops.first()?, dest_ty, empty_name)
            }
            LLVMOpcode::LLVMAddrSpaceCast => {
                LLVMBuildAddrSpaceCast(raw_builder, *materialized_ops.first()?, dest_ty, empty_name)
            }
            LLVMOpcode::LLVMAdd => LLVMBuildAdd(
                raw_builder,
                *materialized_ops.first()?,
                *materialized_ops.get(1)?,
                empty_name,
            ),
            LLVMOpcode::LLVMSub => LLVMBuildSub(
                raw_builder,
                *materialized_ops.first()?,
                *materialized_ops.get(1)?,
                empty_name,
            ),
            LLVMOpcode::LLVMTrunc => {
                LLVMBuildTrunc(raw_builder, *materialized_ops.first()?, dest_ty, empty_name)
            }
            opcode => {
                pdebug!(TAG, "不支持的 ConstantExpr 操作码 {:?}，跳过物化。", opcode);
                return None;
            }
        };

        if inst.is_null() { None } else { Some(inst) }
    }
}

/// ConstantExpr 物化实现（当前唯一入口 `materialize_const_expr_with_leaf` 固定传入 `Some(leaf)`）：
/// 遇到目标叶子时替换为运行期值 `leaf`，其余叶子保留并递归物化引用目标的操作数。
///
/// 搜索使用独立预算。搜索或物化任一阶段耗尽都返回 `None`，且不构建父指令；
/// 已插入的子指令由调用方在失败时删除，避免 add/sub 只替换一侧。
unsafe fn materialize_const_expr_impl(
    raw_builder: LLVMBuilderRef,
    expr: LLVMValueRef,
    target: LLVMValueRef,
    leaf: Option<LLVMValueRef>,
    budget: &mut NodeBudget,
    inserted: &mut Vec<LLVMValueRef>,
) -> Option<LLVMValueRef> {
    if expr.is_null() || !budget.consume() {
        return None;
    }
    if let Some(leaf) = leaf
        && expr == target
    {
        return Some(leaf);
    }
    unsafe {
        if LLVMIsAConstantExpr(expr).is_null() {
            return Some(expr);
        }
        let num_ops = LLVMGetNumOperands(expr);
        let mut materialized_ops = Vec::with_capacity(num_ops as usize);
        for i in 0..num_ops {
            let op = LLVMGetOperand(expr, i as c_uint);
            if op == target {
                materialized_ops.push(materialize_const_expr_impl(
                    raw_builder,
                    op,
                    target,
                    leaf,
                    budget,
                    inserted,
                )?);
                continue;
            }
            // 不与物化共用预算：耗尽必须失败，不能把原 ConstantExpr 留在父指令里。
            let mut probe_budget = NodeBudget::new(0);
            match probe_const_expr_target(op, target, &mut probe_budget) {
                TargetProbe::Uses => {
                    materialized_ops.push(materialize_const_expr_impl(
                        raw_builder,
                        op,
                        target,
                        leaf,
                        budget,
                        inserted,
                    )?);
                }
                TargetProbe::Misses => materialized_ops.push(op),
                TargetProbe::Exhausted => return None,
            }
        }

        let inst = build_const_expr_inst(raw_builder, expr, materialized_ops)?;
        record_inserted(inserted, inst);
        Some(inst)
    }
}

/// 用运行期 `leaf` 替换目标叶子并重建常量表达式树。
/// 不能直接以目标声明物化：全常量操作数会被 IRBuilder 折叠回 ConstantExpr。
///
/// `consumed` 为调用方已知消耗的节点数（通常传 0），用于限制本次物化预算。
/// 失败时删除本函数已插入的指令并返回 `None`；调用方不得据此 `LLVMSetOperand`。
pub(crate) unsafe fn materialize_const_expr_with_leaf(
    raw_builder: LLVMBuilderRef,
    expr: LLVMValueRef,
    target: LLVMValueRef,
    leaf: LLVMValueRef,
    consumed: usize,
) -> Option<LLVMValueRef> {
    let mut budget = NodeBudget::new(consumed);
    let mut inserted = Vec::new();
    let result = unsafe {
        materialize_const_expr_impl(
            raw_builder,
            expr,
            target,
            Some(leaf),
            &mut budget,
            &mut inserted,
        )
    };
    if result.is_none() {
        unsafe { erase_inserted(&inserted) };
    }
    result
}

/// 收集直接或间接引用目标的全部 ConstantExpr（按发现顺序去重）。
pub(crate) unsafe fn collect_const_expr_users(target_ref: LLVMValueRef) -> Vec<LLVMValueRef> {
    unsafe {
        let mut const_exprs = Vec::new();
        let mut seen_exprs: FxHashSet<usize> = FxHashSet::default();
        let mut worklist = vec![target_ref];
        let mut budget = NodeBudget::new(0);

        while let Some(val) = worklist.pop() {
            if !budget.consume() {
                break;
            }
            for_each_user(val, |user| {
                if !LLVMIsAConstantExpr(user).is_null() && seen_exprs.insert(user as usize) {
                    const_exprs.push(user);
                    worklist.push(user);
                }
            });
        }

        const_exprs
    }
}
