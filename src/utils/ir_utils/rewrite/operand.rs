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
