// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// src/utils/ir_utils/rewrite/mod.rs
//
// 各 Pass 共用的 LLVM IR 改写基础工具：
// - Use 遍历与操作数替换；
// - ConstantExpr 展开（peel / materialize）；
// - PHI 前驱可插桩点判定；
// - MSVC WinEH funclet pad 映射与带 `"funclet"` operand bundle 的调用构建。

use std::ffi::{CStr, c_char, c_uint};

use llvm_pass::llvm_sys::LLVMOpcode;
use llvm_pass::llvm_sys::core::{
    LLVMBuildAddrSpaceCast, LLVMBuildBitCast, LLVMBuildCallWithOperandBundles, LLVMBuildGEP2,
    LLVMBuildInBoundsGEP2, LLVMBuildIntToPtr, LLVMBuildPtrToInt, LLVMCountIncoming,
    LLVMCreateBuilderInContext, LLVMCreateOperandBundle, LLVMDisposeBuilder,
    LLVMDisposeOperandBundle, LLVMGetBasicBlockParent, LLVMGetBasicBlockTerminator,
    LLVMGetConstOpcode, LLVMGetFirstBasicBlock, LLVMGetFirstInstruction, LLVMGetFirstUse,
    LLVMGetGEPSourceElementType, LLVMGetIncomingBlock, LLVMGetIncomingValue,
    LLVMGetInstructionOpcode, LLVMGetNextBasicBlock, LLVMGetNextInstruction, LLVMGetNextUse,
    LLVMGetNumOperands, LLVMGetNumSuccessors, LLVMGetOperand, LLVMGetSuccessor, LLVMGetUser,
    LLVMGlobalGetValueType, LLVMIsAConstantExpr, LLVMIsAInstruction, LLVMIsInBounds,
    LLVMPositionBuilderBefore, LLVMSetOperand, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::{
    LLVMBasicBlockRef, LLVMBuilderRef, LLVMContextRef, LLVMOperandBundleRef, LLVMValueRef,
};
use rustc_hash::{FxHashMap, FxHashSet};

/// ConstantExpr 展开的最大递归深度
pub(crate) const MAX_CONST_EXPR_DEPTH: usize = 8;

/// 按函数缓存的 MSVC WinEH funclet pad 映射（基本块 -> 所属 catchpad / cleanuppad）
pub(crate) type FuncletCache = FxHashMap<LLVMValueRef, FxHashMap<LLVMBasicBlockRef, LLVMValueRef>>;

/// 安全遍历 `LLVMValueRef` 的所有 User（允许在回调中就地修改操作数）
pub(crate) unsafe fn for_each_user<F>(val: LLVMValueRef, mut f: F)
where
    F: FnMut(LLVMValueRef),
{
    unsafe {
        let mut use_ref = LLVMGetFirstUse(val);
        while !use_ref.is_null() {
            let next_use = LLVMGetNextUse(use_ref);
            let user = LLVMGetUser(use_ref);
            if !user.is_null() {
                f(user);
            }
            use_ref = next_use;
        }
    }
}

/// 判断指令是否属于不允许在其前方插入普通计算/调用的 EH 指令
#[inline]
pub(crate) fn is_non_insertable_eh_opcode(opcode: LLVMOpcode) -> bool {
    matches!(
        opcode,
        LLVMOpcode::LLVMLandingPad
            | LLVMOpcode::LLVMCatchPad
            | LLVMOpcode::LLVMCleanupPad
            | LLVMOpcode::LLVMCatchSwitch
    )
}

/// 获取 PHI 节点前驱基本块的可插桩终结符（排除空块与 `catchswitch`）
#[inline]
pub(crate) unsafe fn get_phi_incoming_terminator(
    phi_inst: LLVMValueRef,
    incoming_idx: c_uint,
) -> Option<(LLVMBasicBlockRef, LLVMValueRef)> {
    unsafe {
        let incoming_bb = LLVMGetIncomingBlock(phi_inst, incoming_idx);
        if incoming_bb.is_null() {
            return None;
        }
        let terminator = LLVMGetBasicBlockTerminator(incoming_bb);
        if terminator.is_null()
            || LLVMGetInstructionOpcode(terminator) == LLVMOpcode::LLVMCatchSwitch
        {
            return None;
        }
        Some((incoming_bb, terminator))
    }
}

/// 将指令中等于 `old_val` 的操作数全部替换为 `new_val`，返回替换次数
#[inline]
pub(crate) unsafe fn replace_instruction_operand(
    inst: LLVMValueRef,
    old_val: LLVMValueRef,
    new_val: LLVMValueRef,
) -> usize {
    let mut replaced = 0usize;
    unsafe {
        let num_ops = LLVMGetNumOperands(inst);
        for idx in 0..num_ops {
            let idx = idx as c_uint;
            if LLVMGetOperand(inst, idx) == old_val {
                LLVMSetOperand(inst, idx, new_val);
                replaced += 1;
            }
        }
    }
    replaced
}

/// 检查常量表达式是否直接或间接引用了目标声明 / 全局常量
pub(crate) unsafe fn const_expr_uses_target(
    expr: LLVMValueRef,
    target: LLVMValueRef,
    depth: usize,
) -> bool {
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

/// 在指定 builder 位置将依赖目标的 ConstantExpr 展开为等价的普通 LLVM 指令
pub(crate) unsafe fn materialize_const_expr(
    raw_builder: LLVMBuilderRef,
    expr: LLVMValueRef,
    target: LLVMValueRef,
    depth: usize,
) -> Option<LLVMValueRef> {
    if expr.is_null() || depth > MAX_CONST_EXPR_DEPTH {
        return None;
    }
    unsafe {
        if LLVMIsAConstantExpr(expr).is_null() {
            return Some(expr);
        }
        let num_ops = LLVMGetNumOperands(expr);
        let mut materialized_ops = Vec::with_capacity(num_ops as usize);
        for i in 0..num_ops {
            let op = LLVMGetOperand(expr, i as c_uint);
            if const_expr_uses_target(op, target, 0) {
                let sub = materialize_const_expr(raw_builder, op, target, depth + 1)?;
                materialized_ops.push(sub);
            } else {
                materialized_ops.push(op);
            }
        }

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

/// 使用运行期叶子重建常量表达式树。
///
/// 与 [`materialize_const_expr`] 的关键区别：目标叶子被替换为 `leaf`（通常是一条
/// 运行期指令，例如动态解析调用），因此 `ConstantFolder` 不会把整棵树重新折叠成
/// 常量表达式。若直接以目标声明为叶子物化，`getelementptr` / `bitcast` /
/// `ptrtoint` 等操作会因操作数全为常量而被 IRBuilder 折叠，导致后续对叶子的
/// 操作数替换实际没有发生。
pub(crate) unsafe fn materialize_const_expr_with_leaf(
    raw_builder: LLVMBuilderRef,
    expr: LLVMValueRef,
    target: LLVMValueRef,
    leaf: LLVMValueRef,
    depth: usize,
) -> Option<LLVMValueRef> {
    if expr.is_null() || depth > MAX_CONST_EXPR_DEPTH {
        return None;
    }
    if expr == target {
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
            let sub = if op == target || const_expr_uses_target(op, target, depth + 1) {
                materialize_const_expr_with_leaf(raw_builder, op, target, leaf, depth + 1)?
            } else {
                op
            };
            materialized_ops.push(sub);
        }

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

/// 预处理展开引用目标声明 / 全局常量的 ConstantExpr（如 GEP 子切片、bitcast），
/// 使其暴露为直接指令引用，方便后续替换直接作用于指令操作数。
pub(crate) unsafe fn peel_constant_expr_users(ctx_ref: LLVMContextRef, target_ref: LLVMValueRef) {
    unsafe {
        let mut const_exprs = Vec::new();
        let mut seen_exprs = FxHashSet::default();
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

        if const_exprs.is_empty() {
            return;
        }

        let mut target_insts = Vec::new();
        let mut seen_insts = FxHashSet::default();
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

        let raw_builder = LLVMCreateBuilderInContext(ctx_ref);
        if raw_builder.is_null() {
            return;
        }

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
                        LLVMPositionBuilderBefore(raw_builder, terminator);
                        let Some(mat) = materialize_const_expr(raw_builder, in_val, target_ref, 0)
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
                        LLVMPositionBuilderBefore(raw_builder, inst);
                        let Some(mat) = materialize_const_expr(raw_builder, op, target_ref, 0)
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

        LLVMDisposeBuilder(raw_builder);
    }
}

/// 获取基本块首条非 PHI 的 WinEH Pad 指令（catchpad / cleanuppad）
pub(crate) unsafe fn get_block_eh_pad(bb: LLVMBasicBlockRef) -> Option<LLVMValueRef> {
    unsafe {
        let mut first = LLVMGetFirstInstruction(bb);
        while !first.is_null() && LLVMGetInstructionOpcode(first) == LLVMOpcode::LLVMPHI {
            first = LLVMGetNextInstruction(first);
        }
        if !first.is_null()
            && matches!(
                LLVMGetInstructionOpcode(first),
                LLVMOpcode::LLVMCatchPad | LLVMOpcode::LLVMCleanupPad
            )
        {
            Some(first)
        } else {
            None
        }
    }
}

/// 构建函数内基本块到所属 MSVC WinEH funclet pad（catchpad / cleanuppad）的映射表
pub(crate) unsafe fn build_funclet_pad_map(
    function: LLVMValueRef,
) -> FxHashMap<LLVMBasicBlockRef, LLVMValueRef> {
    let mut block_to_pad: FxHashMap<LLVMBasicBlockRef, LLVMValueRef> = FxHashMap::default();
    if function.is_null() {
        return block_to_pad;
    }
    unsafe {
        let mut worklist: Vec<(LLVMBasicBlockRef, LLVMValueRef)> = Vec::new();
        let mut bb = LLVMGetFirstBasicBlock(function);
        while !bb.is_null() {
            if let Some(pad_inst) = get_block_eh_pad(bb) {
                block_to_pad.insert(bb, pad_inst);
                worklist.push((bb, pad_inst));
            }
            bb = LLVMGetNextBasicBlock(bb);
        }

        if worklist.is_empty() {
            return block_to_pad;
        }

        while let Some((current, pad_inst)) = worklist.pop() {
            let terminator = LLVMGetBasicBlockTerminator(current);
            if terminator.is_null() {
                continue;
            }
            if matches!(
                LLVMGetInstructionOpcode(terminator),
                LLVMOpcode::LLVMCatchRet | LLVMOpcode::LLVMCleanupRet
            ) {
                continue;
            }
            for i in 0..LLVMGetNumSuccessors(terminator) {
                let successor = LLVMGetSuccessor(terminator, i);
                if successor.is_null()
                    || block_to_pad.contains_key(&successor)
                    || get_block_eh_pad(successor).is_some()
                {
                    continue;
                }
                block_to_pad.insert(successor, pad_inst);
                worklist.push((successor, pad_inst));
            }
        }
    }
    block_to_pad
}

/// 获取函数的 WinEH funclet 映射（带按函数缓存）
pub(crate) unsafe fn get_or_build_funclet_map(
    cache: &mut FuncletCache,
    function: LLVMValueRef,
) -> &FxHashMap<LLVMBasicBlockRef, LLVMValueRef> {
    cache
        .entry(function)
        .or_insert_with(|| unsafe { build_funclet_pad_map(function) })
}

/// 在指定指令前构建无参调用，若位于 MSVC WinEH funclet 内则自动附带 `"funclet"` operand bundle
pub(crate) unsafe fn build_funclet_call(
    ctx_ref: LLVMContextRef,
    callee_fn_ref: LLVMValueRef,
    insert_before_inst: LLVMValueRef,
    insert_bb: LLVMBasicBlockRef,
    funclet_cache: &mut FuncletCache,
    call_name: &CStr,
) -> Option<LLVMValueRef> {
    unsafe {
        let parent_fn = LLVMGetBasicBlockParent(insert_bb);
        let pad_opt = if !parent_fn.is_null() {
            get_or_build_funclet_map(funclet_cache, parent_fn)
                .get(&insert_bb)
                .copied()
        } else {
            None
        };

        let raw_builder = LLVMCreateBuilderInContext(ctx_ref);
        if raw_builder.is_null() {
            return None;
        }
        LLVMPositionBuilderBefore(raw_builder, insert_before_inst);

        let fn_ty = LLVMGlobalGetValueType(callee_fn_ref);
        let call_ref = if let Some(mut pad_inst) = pad_opt {
            let tag = b"funclet";
            let bundle = LLVMCreateOperandBundle(
                tag.as_ptr() as *const c_char,
                tag.len(),
                &mut pad_inst as *mut LLVMValueRef,
                1,
            );
            if bundle.is_null() {
                LLVMDisposeBuilder(raw_builder);
                return None;
            }
            let mut bundles: [LLVMOperandBundleRef; 1] = [bundle];
            let res = LLVMBuildCallWithOperandBundles(
                raw_builder,
                fn_ty,
                callee_fn_ref,
                std::ptr::null_mut(),
                0,
                bundles.as_mut_ptr(),
                1,
                call_name.as_ptr(),
            );
            LLVMDisposeOperandBundle(bundle);
            res
        } else {
            LLVMBuildCallWithOperandBundles(
                raw_builder,
                fn_ty,
                callee_fn_ref,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                0,
                call_name.as_ptr(),
            )
        };

        LLVMDisposeBuilder(raw_builder);
        if call_ref.is_null() {
            None
        } else {
            Some(call_ref)
        }
    }
}
