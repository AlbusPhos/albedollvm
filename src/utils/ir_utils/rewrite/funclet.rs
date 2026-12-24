// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rewrite/funclet.rs

//! WinEH funclet 映射、EH 不可插桩指令判定与 funclet 内调用构建。

use std::ffi::{CStr, c_uint};

use llvm_pass::llvm_sys::LLVMOpcode;
use llvm_pass::llvm_sys::core::{
    LLVMBuildCallWithOperandBundles, LLVMGetBasicBlockParent, LLVMGetBasicBlockTerminator,
    LLVMGetFirstBasicBlock, LLVMGetFirstInstruction, LLVMGetInstructionOpcode,
    LLVMGetNextBasicBlock, LLVMGetNextInstruction, LLVMGetNumOperands, LLVMGetNumSuccessors,
    LLVMGetOperand, LLVMGetParentCatchSwitch, LLVMGetSuccessor, LLVMGlobalGetValueType,
    LLVMIsAConstantTokenNone,
};
use llvm_pass::llvm_sys::prelude::{LLVMBasicBlockRef, LLVMContextRef, LLVMValueRef};
use rustc_hash::FxHashMap;

use crate::utils::ir_utils::llvm_raw::{RawBuilder, RawOperandBundle};

/// 是否属于前方不可插入普通计算/调用的 EH 指令。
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

/// 获取基本块首条非 PHI 的 WinEH pad 指令（catchpad / cleanuppad）。
///
/// # Safety
///
/// `bb` 须为存活 `LLVMContext` 中某函数的有效基本块；调用期间该块及其指令链表
/// 不得被删除或修改，返回的 pad 指令随所属基本块存活。
unsafe fn get_block_eh_pad(bb: LLVMBasicBlockRef) -> Option<LLVMValueRef> {
    // SAFETY: bb 为存活基本块，LLVMGetFirstInstruction / LLVMGetNextInstruction 只读
    // 遍历指令链，LLVMGetInstructionOpcode 查询当前非空指令，返回的 pad 属于该块。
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

/// `catchret` / `cleanupret` 后继应继承的 parent pad。
///
/// catchret 取 catchswitch 的 parent，cleanupret 取 cleanuppad 的 parent。
/// parent 为 `token none` 时返回 `None`（无色），与真正的根块相同；不得一律截断。
///
/// # Safety
///
/// `terminator` 须为存活 `LLVMContext` 中某函数的有效终结指令；catchret/cleanupret
/// 的操作数以及对应 catchswitch/cleanuppad 须为同一函数内结构完整且存活的 EH pad。
unsafe fn successor_pad_after_ret(terminator: LLVMValueRef) -> Option<LLVMValueRef> {
    // SAFETY: terminator 为存活指令，LLVMGetInstructionOpcode / LLVMGetOperand /
    // LLVMGetNumOperands 只读查询且索引均在对应指令操作数范围内；catchswitch 与
    // cleanuppad 属同一存活函数，parent 返回值在调用期间有效。
    unsafe {
        let parent = match LLVMGetInstructionOpcode(terminator) {
            LLVMOpcode::LLVMCatchRet => {
                let catchpad = LLVMGetOperand(terminator, 0);
                if catchpad.is_null() {
                    return None;
                }
                let catchswitch = LLVMGetParentCatchSwitch(catchpad);
                if catchswitch.is_null() {
                    return None;
                }
                // parent pad 是操作数 0；操作数 1 起才是 unwind / handler。
                LLVMGetOperand(catchswitch, 0)
            }
            LLVMOpcode::LLVMCleanupRet => {
                let cleanuppad = LLVMGetOperand(terminator, 0);
                if cleanuppad.is_null() {
                    return None;
                }
                let num_ops = LLVMGetNumOperands(cleanuppad);
                if num_ops <= 0 {
                    return None;
                }
                // FuncletPad 的 parent 是最后一个操作数（Op<-1>），参数排在它前面。
                LLVMGetOperand(cleanuppad, (num_ops - 1) as c_uint)
            }
            _ => return None,
        };
        if parent.is_null() || !LLVMIsAConstantTokenNone(parent).is_null() {
            None
        } else {
            Some(parent)
        }
    }
}

/// 构建基本块到所属 WinEH funclet pad 的映射表。
///
/// # Safety
///
/// `function` 须为存活 `LLVMContext` 中的有效函数值或空指针；调用期间函数内的
/// 基本块、终结指令与 EH pad 不得被删除或改写，返回映射中的裸引用随函数存活。
unsafe fn build_funclet_pad_map(
    function: LLVMValueRef,
) -> FxHashMap<LLVMBasicBlockRef, LLVMValueRef> {
    let mut block_to_pad: FxHashMap<LLVMBasicBlockRef, LLVMValueRef> = FxHashMap::default();
    if function.is_null() {
        return block_to_pad;
    }
    // SAFETY: function 已判空且为存活函数，基本块迭代与终结指令/后继查询只读 CFG；
    // worklist 仅在本调用内借用同函数存活的块与 pad 指令，映射键值在函数存活期间有效。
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
            let opcode = LLVMGetInstructionOpcode(terminator);
            // catchret/cleanupret 的后继离开当前 pad，改用 parent；token none 才保持无色。
            let succ_pad = if matches!(
                opcode,
                LLVMOpcode::LLVMCatchRet | LLVMOpcode::LLVMCleanupRet
            ) {
                let Some(parent) = successor_pad_after_ret(terminator) else {
                    continue;
                };
                parent
            } else {
                pad_inst
            };
            for i in 0..LLVMGetNumSuccessors(terminator) {
                let successor = LLVMGetSuccessor(terminator, i);
                if successor.is_null()
                    || block_to_pad.contains_key(&successor)
                    || get_block_eh_pad(successor).is_some()
                {
                    continue;
                }
                block_to_pad.insert(successor, succ_pad);
                worklist.push((successor, succ_pad));
            }
        }
    }
    block_to_pad
}

/// 按函数缓存的 WinEH funclet pad 映射。
#[derive(Default)]
pub(crate) struct FuncletCache {
    maps: FxHashMap<LLVMValueRef, FxHashMap<LLVMBasicBlockRef, LLVMValueRef>>,
}

impl FuncletCache {
    /// 获取或构建指定函数的块到 funclet pad 的映射。
    ///
    /// # Safety
    ///
    /// `function` 须为存活 `LLVMContext` 中的有效函数值或空指针；调用期间函数及其
    /// 基本块/指令不得被删除或改写，CFG 变更后须先 `invalidate` 再调用。
    unsafe fn funclet_map(
        &mut self,
        function: LLVMValueRef,
    ) -> &FxHashMap<LLVMBasicBlockRef, LLVMValueRef> {
        // SAFETY: function 为调用方保证存活的函数值（可为空），缓存映射的块/pad 引用
        // 随该函数存活；缓存缺失时 build_funclet_pad_map 只读构建，CFG 变更须先 invalidate。
        self.maps
            .entry(function)
            .or_insert_with(|| unsafe { build_funclet_pad_map(function) })
    }

    /// 返回基本块所属的 funclet pad；不在 funclet 中返回 `None`。
    ///
    /// # Safety
    ///
    /// `function` 须为存活函数值，`block` 须为属于该函数或同上下文存活的基本块；
    /// 调用期间函数与基本块不得被删除，CFG 变更后须先 `invalidate` 缓存。
    pub(crate) unsafe fn funclet_pad(
        &mut self,
        function: LLVMValueRef,
        block: LLVMBasicBlockRef,
    ) -> Option<LLVMValueRef> {
        // SAFETY: function 与 block 由调用方保证存活，funclet_map 返回本函数独占缓存的
        // 只读引用且仅在本次查询期间使用，键为同上下文存活基本块。
        unsafe { self.funclet_map(function).get(&block).copied() }
    }

    /// 判断基本块是否位于 WinEH funclet 区域。
    ///
    /// # Safety
    ///
    /// `function` 须为存活函数值，`block` 须为属于该函数或同上下文存活的基本块；
    /// 调用期间函数与基本块不得被删除，CFG 变更后须先 `invalidate` 缓存。
    pub(crate) unsafe fn contains_block(
        &mut self,
        function: LLVMValueRef,
        block: LLVMBasicBlockRef,
    ) -> bool {
        // SAFETY: function 与 block 由调用方保证存活，funclet_map 返回本函数缓存的
        // 只读映射，仅做键查询且不将引用带出本调用。
        unsafe { self.funclet_map(function).contains_key(&block) }
    }

    /// 丢弃指定函数的缓存映射；插入新块或改写 CFG 后必须调用以强制重建。
    pub(crate) fn invalidate(&mut self, function: LLVMValueRef) {
        self.maps.remove(&function);
    }

    /// 在指定指令前构建调用（可带实参）；funclet 内自动附带 `"funclet"` bundle。
    ///
    /// 输入无效（如缺少 `RawBuilder` 或 operand bundle 构造失败）时返回 `None`。
    ///
    /// # Safety
    ///
    /// `ctx_ref`、`callee_fn_ref`、`insert_before_inst` 与 `insert_bb` 必须属于同一
    /// 存活 `LLVMContext`，且 `insert_before_inst` 位于 `insert_bb` 内；`args` 中的值
    /// 需与调用处于同一上下文并在调用构建期间存活；`call_name` 需在调用期间有效。
    /// `self` 的缓存须与函数当前 CFG 同步（CFG 变更后先 `invalidate`）。
    pub(crate) unsafe fn build_call(
        &mut self,
        ctx_ref: LLVMContextRef,
        callee_fn_ref: LLVMValueRef,
        args: &mut [LLVMValueRef],
        insert_before_inst: LLVMValueRef,
        insert_bb: LLVMBasicBlockRef,
        call_name: &CStr,
    ) -> Option<LLVMValueRef> {
        // SAFETY: ctx_ref / callee_fn_ref / insert_before_inst / insert_bb 属同一存活
        // 上下文，insert_bb 的父函数与 insert_before_inst 均在存活函数内；args 为同上下文
        // 存活值，RawBuilder 在栈上借用 builder 并在调用后释放，funclet bundle 的 pad 值存活。
        unsafe {
            let parent_fn = LLVMGetBasicBlockParent(insert_bb);
            let pad_opt = if !parent_fn.is_null() {
                self.funclet_pad(parent_fn, insert_bb)
            } else {
                None
            };

            let builder = RawBuilder::new(ctx_ref)?;
            builder.position_before(insert_before_inst);

            let fn_ty = LLVMGlobalGetValueType(callee_fn_ref);
            let arg_count = args.len() as u32;
            let call_ref = if let Some(mut pad_inst) = pad_opt {
                let tag = b"funclet";
                let bundle = RawOperandBundle::new(tag, std::slice::from_mut(&mut pad_inst))?;
                let mut bundles = [bundle.as_raw()];
                LLVMBuildCallWithOperandBundles(
                    builder.as_raw(),
                    fn_ty,
                    callee_fn_ref,
                    args.as_mut_ptr(),
                    arg_count,
                    bundles.as_mut_ptr(),
                    1,
                    call_name.as_ptr(),
                )
            } else {
                LLVMBuildCallWithOperandBundles(
                    builder.as_raw(),
                    fn_ty,
                    callee_fn_ref,
                    args.as_mut_ptr(),
                    arg_count,
                    std::ptr::null_mut(),
                    0,
                    call_name.as_ptr(),
                )
            };

            if call_ref.is_null() {
                None
            } else {
                Some(call_ref)
            }
        }
    }
}

/// 在指定指令前构建无参调用；funclet 内自动附带 `"funclet"` operand bundle。
///
/// 输入无效或构造失败时返回 `None`。
///
/// # Safety
///
/// `ctx_ref`、`callee_fn_ref`、`insert_before_inst` 与 `insert_bb` 必须属于同一
/// 存活 `LLVMContext`，且 `insert_before_inst` 位于 `insert_bb` 内；`call_name`
/// 需在调用期间有效。`funclet_cache` 须与目标函数当前 CFG 同步且存活至调用返回，
/// CFG 变更后须先 `invalidate`。
pub(crate) unsafe fn build_funclet_call(
    ctx_ref: LLVMContextRef,
    callee_fn_ref: LLVMValueRef,
    insert_before_inst: LLVMValueRef,
    insert_bb: LLVMBasicBlockRef,
    funclet_cache: &mut FuncletCache,
    call_name: &CStr,
) -> Option<LLVMValueRef> {
    // SAFETY: ctx_ref / callee_fn_ref / insert_before_inst / insert_bb 属同一存活上下文
    // 且 insert_before_inst 在 insert_bb 内；funclet_cache 存活并在 CFG 变更后已失效重建，
    // 空实参切片与有效 call_name 满足 build_call 的前置条件。
    unsafe {
        funclet_cache.build_call(
            ctx_ref,
            callee_fn_ref,
            &mut [],
            insert_before_inst,
            insert_bb,
            call_name,
        )
    }
}
