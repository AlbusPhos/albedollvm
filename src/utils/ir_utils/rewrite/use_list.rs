// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rewrite/use_list.rs

//! LLVM Use 链表遍历辅助。

use llvm_pass::llvm_sys::core::{LLVMGetFirstUse, LLVMGetNextUse, LLVMGetUser};
use llvm_pass::llvm_sys::prelude::LLVMValueRef;

/// 遍历 `LLVMValueRef` 的所有 User（允许回调中修改操作数）。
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
