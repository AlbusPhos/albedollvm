// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rewrite/operand.rs

//! 指令操作数替换辅助。

use std::ffi::c_uint;

use llvm_pass::llvm_sys::core::{LLVMGetNumOperands, LLVMGetOperand, LLVMSetOperand};
use llvm_pass::llvm_sys::prelude::LLVMValueRef;

/// 将指令中等于 `old_val` 的操作数替换为 `new_val`，返回替换次数。
///
/// # Safety
///
/// `inst` 须为存活 `LLVMContext` 中的有效指令值，`old_val` 与 `new_val` 须属于同一
/// 存活上下文；`new_val` 的类型须满足所有被替换操作数位置的类型约束，且替换不得
/// 破坏终结指令/PHI 等结构不变量。
#[inline]
pub(crate) unsafe fn replace_instruction_operand(
    inst: LLVMValueRef,
    old_val: LLVMValueRef,
    new_val: LLVMValueRef,
) -> usize {
    let mut replaced = 0usize;
    // SAFETY: inst 为存活指令，num_ops 为其当前操作数数量，idx 均在 0..num_ops 内；
    // old_val / new_val 为同上下文存活值，LLVMSetOperand 仅替换匹配操作数且不删除值。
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
