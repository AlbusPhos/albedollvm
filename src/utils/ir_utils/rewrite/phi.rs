// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rewrite/phi.rs

//! PHI 入边与前驱终结符查询。

use std::ffi::c_uint;

use llvm_pass::llvm_sys::LLVMOpcode;
use llvm_pass::llvm_sys::core::{
    LLVMGetBasicBlockTerminator, LLVMGetIncomingBlock, LLVMGetInstructionOpcode,
};
use llvm_pass::llvm_sys::prelude::{LLVMBasicBlockRef, LLVMValueRef};

/// 获取 PHI 前驱块的可插桩终结符（排除空块与 `catchswitch`）。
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
