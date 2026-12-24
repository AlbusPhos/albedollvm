// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/llvm_raw.rs

//! raw LLVM C API 资源的最小 RAII 封装，避免错误路径遗漏 Dispose。

use std::ffi::{c_char, c_uint};

use llvm_pass::llvm_sys::core::{
    LLVMCreateBuilderInContext, LLVMCreateOperandBundle, LLVMDisposeBuilder,
    LLVMDisposeOperandBundle, LLVMPositionBuilderBefore,
};
use llvm_pass::llvm_sys::prelude::{
    LLVMBuilderRef, LLVMContextRef, LLVMOperandBundleRef, LLVMValueRef,
};

/// `LLVMBuilderRef` 的所有权封装，Drop 时释放。
pub(crate) struct RawBuilder {
    raw: LLVMBuilderRef,
}

impl RawBuilder {
    /// 在指定上下文创建 builder；失败返回 `None`。
    ///
    /// 调用前提：`ctx_ref` 必须是当前线程存活的 `LLVMContext`；`as_raw()` 返回的
    /// 指针只能在 `self` 存活期间、与该上下文一致地使用，不得跨线程或在 `Drop` 后继续持有。
    pub(crate) fn new(ctx_ref: LLVMContextRef) -> Option<Self> {
        // SAFETY: ctx_ref 是调用方保证存活的 LLVMContext；返回的非空 builder 归属该上下文。
        let raw = unsafe { LLVMCreateBuilderInContext(ctx_ref) };
        (!raw.is_null()).then_some(Self { raw })
    }

    /// 将 builder 定位到指令之前；调用方需保证该指令存活且属于同一上下文。
    ///
    /// 调用前提：`inst` 必须非空且是与构建器同一 LLVMContext 中的存活指令；定位后到下次
    /// 定位之间不得删除该指令。
    pub(crate) fn position_before(&self, inst: LLVMValueRef) {
        // SAFETY: self.raw 属于存活上下文，inst 为同上下文存活指令；定位后调用方维持其存活。
        unsafe {
            LLVMPositionBuilderBefore(self.raw, inst);
        }
    }

    /// 返回底层原始指针；生命周期由 `self` 约束。
    pub(crate) fn as_raw(&self) -> LLVMBuilderRef {
        self.raw
    }
}

impl Drop for RawBuilder {
    fn drop(&mut self) {
        // SAFETY: self.raw 由 new 创建且尚未释放，Drop 独占释放且上下文仍存活。
        unsafe {
            LLVMDisposeBuilder(self.raw);
        }
    }
}

/// `LLVMOperandBundleRef` 的所有权封装，Drop 时释放。
pub(crate) struct RawOperandBundle {
    raw: LLVMOperandBundleRef,
}

impl RawOperandBundle {
    /// 使用 tag 与参数创建 operand bundle；失败返回 `None`。
    ///
    /// 调用前提：`args` 中的值必须与后续挂载该 bundle 的调用处于同一 `LLVMContext` 且在
    /// bundle 使用期间存活；`tag` 为 ASCII 字节串，长度由 `tag.len()` 指定，
    /// 不要求 NUL 终止。
    pub(crate) fn new(tag: &[u8], args: &mut [LLVMValueRef]) -> Option<Self> {
        // SAFETY: tag 与 args 指针/长度在调用期间有效，args 值属于同一存活上下文；
        // 非空返回的 bundle 归该上下文所有。
        let raw = unsafe {
            LLVMCreateOperandBundle(
                tag.as_ptr() as *const c_char,
                tag.len(),
                args.as_mut_ptr(),
                args.len() as c_uint,
            )
        };
        (!raw.is_null()).then_some(Self { raw })
    }

    /// 返回底层原始指针；生命周期由 `self` 约束。
    pub(crate) fn as_raw(&self) -> LLVMOperandBundleRef {
        self.raw
    }
}

impl Drop for RawOperandBundle {
    fn drop(&mut self) {
        // SAFETY: self.raw 由 new 创建且尚未释放，Drop 独占释放且上下文仍存活。
        unsafe {
            LLVMDisposeOperandBundle(self.raw);
        }
    }
}
