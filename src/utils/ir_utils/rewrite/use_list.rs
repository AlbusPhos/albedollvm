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

/// 遍历 `LLVMValueRef` 的所有 User（允许回调中修改操作数或删除当前 User）。
///
/// 先快照全部 User 再逐个回调：回调中改写操作数或删除当前 User 会释放/重排
/// 底层 Use 链表节点，继续沿旧链表迭代会读到悬垂 `Use*`。快照只反映调用开始
/// 时的 User 集合，回调内新增的 User 不会被本次遍历访问；回调也不得删除尚未
/// 回调的其它 User（快照中的裸指针会失效）。
///
/// # Safety
///
/// `val` 须为存活 `LLVMContext` 中的有效 `LLVMValueRef`；除回调中对当前 User 的
/// 改写/删除外，调用期间不得删除快照中的其它 User 或并发修改上下文 IR 与 Use 链表。
pub(crate) unsafe fn for_each_user<F>(val: LLVMValueRef, mut f: F)
where
    F: FnMut(LLVMValueRef),
{
    // SAFETY: val 为存活值，快照阶段只读遍历 Use 链表；回调阶段不再解引用 Use 节点，
    // 且按文档约定回调不删除待回调的其它 User，避免快照中的裸指针悬垂。
    unsafe {
        let mut users = Vec::new();
        let mut use_ref = LLVMGetFirstUse(val);
        while !use_ref.is_null() {
            let user = LLVMGetUser(use_ref);
            if !user.is_null() {
                users.push(user);
            }
            use_ref = LLVMGetNextUse(use_ref);
        }
        for user in users {
            f(user);
        }
    }
}
