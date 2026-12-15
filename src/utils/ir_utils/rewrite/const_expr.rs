// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rewrite/const_expr.rs

//! `ConstantExpr` 用户发现、运行期物化与引用剥离。

use std::ffi::c_uint;

use llvm_pass::llvm_sys::LLVMOpcode;
use llvm_pass::llvm_sys::core::{
    LLVMBuildAddrSpaceCast, LLVMBuildBitCast, LLVMBuildGEP2, LLVMBuildInBoundsGEP2,
    LLVMBuildIntToPtr, LLVMBuildPtrToInt, LLVMCountIncoming, LLVMGetConstOpcode,
    LLVMGetGEPSourceElementType, LLVMGetIncomingValue, LLVMGetInstructionOpcode,
    LLVMGetNumOperands, LLVMGetOperand, LLVMIsAConstantExpr, LLVMIsAInstruction, LLVMIsInBounds,
    LLVMSetOperand, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::{LLVMBuilderRef, LLVMContextRef, LLVMValueRef};
use rustc_hash::{FxHashMap, FxHashSet};

use super::funclet::is_non_insertable_eh_opcode;
use super::phi::get_phi_incoming_terminator;
use super::use_list::for_each_user;
use crate::utils::ir_utils::llvm_raw::RawBuilder;

/// ConstantExpr 展开最大递归深度。
const MAX_CONST_EXPR_DEPTH: usize = 8;

/// 常量表达式是否直接或间接引用目标。
unsafe fn const_expr_uses_target(expr: LLVMValueRef, target: LLVMValueRef, depth: usize) -> bool {
    if expr.is_null() || depth > MAX_CONST_EXPR_DEPTH {
        return false;
    }
    if expr == target {
        return true;
    }
    unsafe {
        if LLVMIsAConstantExpr(expr).is_null() {
            return false;
        }
        let num_ops = LLVMGetNumOperands(expr);
        for i in 0..num_ops {
            let op = LLVMGetOperand(expr, i as c_uint);
            if op == target || const_expr_uses_target(op, target, depth + 1) {
                return true;
            }
        }
        false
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
            _ => return None,
        };

        if inst.is_null() { None } else { Some(inst) }
    }
}

/// 统一的 ConstantExpr 物化实现：
/// - `leaf == None`：保留目标本身，依赖目标的操作数递归物化；
/// - `leaf == Some(v)`：遇到目标叶子时替换为运行期值 `v` 并重建表达式树。
unsafe fn materialize_const_expr_impl(
    raw_builder: LLVMBuilderRef,
    expr: LLVMValueRef,
    target: LLVMValueRef,
    leaf: Option<LLVMValueRef>,
    depth: usize,
) -> Option<LLVMValueRef> {
    if expr.is_null() || depth > MAX_CONST_EXPR_DEPTH {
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
            let needs_materialize = if leaf.is_some() {
                op == target || const_expr_uses_target(op, target, depth + 1)
            } else {
                const_expr_uses_target(op, target, 0)
            };
            let value = if needs_materialize {
                materialize_const_expr_impl(raw_builder, op, target, leaf, depth + 1)?
            } else {
                op
            };
            materialized_ops.push(value);
        }

        build_const_expr_inst(raw_builder, expr, materialized_ops)
    }
}

/// 在 builder 位置将依赖目标的 ConstantExpr 展开为普通指令。
pub(crate) unsafe fn materialize_const_expr(
    raw_builder: LLVMBuilderRef,
    expr: LLVMValueRef,
    target: LLVMValueRef,
    depth: usize,
) -> Option<LLVMValueRef> {
    unsafe { materialize_const_expr_impl(raw_builder, expr, target, None, depth) }
}

/// 用运行期 `leaf` 替换目标叶子并重建常量表达式树。
/// 不能直接以目标声明物化：全常量操作数会被 IRBuilder 折叠回 ConstantExpr。
pub(crate) unsafe fn materialize_const_expr_with_leaf(
    raw_builder: LLVMBuilderRef,
    expr: LLVMValueRef,
    target: LLVMValueRef,
    leaf: LLVMValueRef,
    depth: usize,
) -> Option<LLVMValueRef> {
    unsafe { materialize_const_expr_impl(raw_builder, expr, target, Some(leaf), depth) }
}

/// 收集直接或间接引用目标的全部 ConstantExpr（按发现顺序去重）。
pub(crate) unsafe fn collect_const_expr_users(target_ref: LLVMValueRef) -> Vec<LLVMValueRef> {
    unsafe {
        let mut const_exprs = Vec::new();
        let mut seen_exprs: FxHashSet<usize> = FxHashSet::default();
        let mut worklist = vec![(target_ref, 0usize)];

        while let Some((val, depth)) = worklist.pop() {
            if depth >= MAX_CONST_EXPR_DEPTH {
                continue;
            }
            for_each_user(val, |user| {
                if !LLVMIsAConstantExpr(user).is_null() && seen_exprs.insert(user as usize) {
                    const_exprs.push(user);
                    worklist.push((user, depth + 1));
                }
            });
        }

        const_exprs
    }
}

/// 展开引用目标的 ConstantExpr，使其暴露为直接指令操作数。
pub(crate) unsafe fn peel_constant_expr_users(ctx_ref: LLVMContextRef, target_ref: LLVMValueRef) {
    unsafe {
        let const_exprs = collect_const_expr_users(target_ref);
        if const_exprs.is_empty() {
            return;
        }
        let seen_exprs: FxHashSet<usize> = const_exprs.iter().map(|&expr| expr as usize).collect();

        let mut target_insts = Vec::new();
        let mut seen_insts: FxHashSet<usize> = FxHashSet::default();
        for &ce in &const_exprs {
            for_each_user(ce, |user| {
                if !LLVMIsAInstruction(user).is_null() && seen_insts.insert(user as usize) {
                    target_insts.push(user);
                }
            });
        }

        if target_insts.is_empty() {
            return;
        }

        let Some(raw_builder) = RawBuilder::new(ctx_ref) else {
            return;
        };

        for inst in target_insts {
            let opcode = LLVMGetInstructionOpcode(inst);
            if opcode == LLVMOpcode::LLVMPHI {
                let incoming_count = LLVMCountIncoming(inst);
                let mut edge_cache: FxHashMap<(usize, usize), LLVMValueRef> = FxHashMap::default();
                for idx in 0..incoming_count {
                    let in_val = LLVMGetIncomingValue(inst, idx);
                    if !seen_exprs.contains(&(in_val as usize)) {
                        continue;
                    }
                    let Some((incoming_bb, terminator)) = get_phi_incoming_terminator(inst, idx)
                    else {
                        continue;
                    };
                    let key = (incoming_bb as usize, in_val as usize);
                    let replacement = if let Some(&cached) = edge_cache.get(&key) {
                        cached
                    } else {
                        raw_builder.position_before(terminator);
                        let Some(mat) =
                            materialize_const_expr(raw_builder.as_raw(), in_val, target_ref, 0)
                        else {
                            continue;
                        };
                        edge_cache.insert(key, mat);
                        mat
                    };
                    LLVMSetOperand(inst, idx, replacement);
                }
            } else {
                if is_non_insertable_eh_opcode(opcode) {
                    continue;
                }
                let num_ops = LLVMGetNumOperands(inst);
                let mut op_cache: FxHashMap<usize, LLVMValueRef> = FxHashMap::default();
                for idx in 0..num_ops {
                    let idx = idx as c_uint;
                    let op = LLVMGetOperand(inst, idx);
                    if !seen_exprs.contains(&(op as usize)) {
                        continue;
                    }
                    let replacement = if let Some(&cached) = op_cache.get(&(op as usize)) {
                        cached
                    } else {
                        raw_builder.position_before(inst);
                        let Some(mat) =
                            materialize_const_expr(raw_builder.as_raw(), op, target_ref, 0)
                        else {
                            continue;
                        };
                        op_cache.insert(op as usize, mat);
                        mat
                    };
                    LLVMSetOperand(inst, idx, replacement);
                }
            }
        }
    }
}
