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

/// 单次 probe / 主物化递归允许消耗的节点预算上限；每个非目标操作数另有独立 probe 预算。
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
///
/// # Safety
///
/// `expr` 与 `target` 须为同一存活 `LLVMContext` 中的有效值（`expr` 可为空）；
/// 非空 `ConstantExpr` 的操作数链在调用期间保持存活，`budget` 由调用方独占持有。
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
    // SAFETY: expr 已确认非空且与 target 同属存活上下文；LLVMIsAConstantExpr /
    // LLVMGetNumOperands / LLVMGetOperand 只读查询，i 在 0..num_ops 范围内，
    // 递归受 budget 限制且操作数链在调用期间存活。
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
///
/// # Safety
///
/// `inserted` 中每个值都必须是本次物化在当前存活基本块内新建、尚未删除的指令，
/// 且按插入顺序排列：逆序删除时已无仍留在列表中的使用者，列表不含叶子运行期值。
unsafe fn erase_inserted(inserted: &[LLVMValueRef]) {
    for &inst in inserted.iter().rev() {
        // SAFETY: inst 是本次物化在当前 builder 插入点创建的指令，仍挂在基本块上；
        // 逆序删除保证它已经没有仍留在列表中的使用者。叶子运行期值不在此列表中。
        unsafe { LLVMInstructionEraseFromParent(inst) }
    }
}

/// 记录本次物化新建的指令，供失败回滚时删除。
///
/// # Safety
///
/// `value` 须为同一存活 `LLVMContext` 中的有效 `LLVMValueRef` 或空指针；
/// 调用只做类型查询，不改变值或 `inserted` 中已有元素的存活状态。
unsafe fn record_inserted(inserted: &mut Vec<LLVMValueRef>, value: LLVMValueRef) {
    // SAFETY: value 已判空且属于调用方存活的上下文，LLVMIsAInstruction 只读判断其是否为指令。
    if !value.is_null() && unsafe { !LLVMIsAInstruction(value).is_null() } {
        inserted.push(value);
    }
}

/// 按 ConstantExpr 的操作码在当前 builder 位置构建对应普通指令。
///
/// # Safety
///
/// `raw_builder` 须为属于某存活 `LLVMContext` 且已定位在合法插入点的有效 builder；
/// `expr` 须为同一上下文中存活的 `ConstantExpr`，`materialized_ops` 中每个值须与该
/// 上下文及对应操作数类型匹配并在构建期间保持存活。
unsafe fn build_const_expr_inst(
    raw_builder: LLVMBuilderRef,
    expr: LLVMValueRef,
    materialized_ops: Vec<LLVMValueRef>,
) -> Option<LLVMValueRef> {
    // SAFETY: raw_builder 已定位在存活基本块插入点，expr 为同上下文 ConstantExpr；
    // LLVMTypeOf / LLVMGetConstOpcode / LLVMGetGEPSourceElementType / LLVMIsInBounds
    // 为只读查询，materialized_ops 为同上下文存活值且 GEP 索引指针/长度配对有效。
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
///
/// # Safety
///
/// `raw_builder`、`expr`、`target` 与可选 `leaf` 须属于同一存活 `LLVMContext` 并在
/// 调用期间存活；`expr` 可为空，`leaf` 非空时需能替换目标叶子所在操作数位置；
/// `budget` 与 `inserted` 由调用方独占持有，`inserted` 按插入顺序累积本次新建指令。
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
    // SAFETY: expr 非空且与 target/leaf 同属存活上下文；LLVMIsAConstantExpr /
    // LLVMGetNumOperands / LLVMGetOperand 只读查询，i 在操作数范围内，递归受 budget 限制；
    // 构建出的指令记录到 inserted 并由调用方在失败时逆序删除。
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
///
/// # Safety
///
/// `raw_builder`、`expr`、`target` 与 `leaf` 必须属于同一存活 `LLVMContext`；
/// `raw_builder` 需已定位在存活基本块的合法插入点，`expr` 需为有效可空引用，
/// `leaf` 的类型需与目标叶子被替换处兼容；调用期间这些值不得被删除。
pub(crate) unsafe fn materialize_const_expr_with_leaf(
    raw_builder: LLVMBuilderRef,
    expr: LLVMValueRef,
    target: LLVMValueRef,
    leaf: LLVMValueRef,
    consumed: usize,
) -> Option<LLVMValueRef> {
    let mut budget = NodeBudget::new(consumed);
    let mut inserted = Vec::new();
    // SAFETY: raw_builder / expr / target / leaf 由调用方保证同属存活上下文；
    // budget 与 inserted 为本函数栈上独占对象，impl 仅经 builder 在合法插入点建指令。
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
        // SAFETY: inserted 仅含本次调用经 record_inserted 记录的指令，逆序删除时
        // 父指令先于子指令移除，且失败路径未把结果交给调用方或外部使用者。
        unsafe { erase_inserted(&inserted) };
    }
    result
}

/// 收集直接或间接引用目标的 `ConstantExpr`（按发现顺序去重，最多收集预算内结果）。
///
/// 节点预算耗尽时停止遍历并返回已收集的部分列表，调用方不得将其视为完整集合。
///
/// # Safety
///
/// `target_ref` 须为存活 `LLVMContext` 中的有效 `LLVMValueRef`；遍历期间其 Use 链表
/// 与引用到的 `ConstantExpr` 不得被删除或并发修改。
pub(crate) unsafe fn collect_const_expr_users(target_ref: LLVMValueRef) -> Vec<LLVMValueRef> {
    // SAFETY: target_ref 为存活值，for_each_user 先快照 User 再回调；回调只做
    // LLVMIsAConstantExpr 只读判断并写入局部集合，预算限制遍历规模，结果引用保持有效。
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
