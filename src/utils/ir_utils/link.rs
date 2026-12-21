// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/link.rs

//! 将临时 LLVM IR 文本模块解析并链接进宿主模块，补充 ThinLTO GUID 元数据，
//! 并按选项收敛新导入定义的链接属性。

use llvm_pass::inkwell::context::ContextRef;
use llvm_pass::inkwell::memory_buffer::MemoryBuffer;
use llvm_pass::inkwell::module::{Linkage, Module};
use llvm_pass::inkwell::values::AsValueRef;
use llvm_pass::llvm_sys::LLVMDLLStorageClass;
use llvm_pass::llvm_sys::core::{
    LLVMConstInt, LLVMContextSetDiscardValueNames, LLVMContextShouldDiscardValueNames,
    LLVMGetMDKindIDInContext, LLVMGetMetadata, LLVMGetModuleContext, LLVMGlobalSetMetadata,
    LLVMInt64TypeInContext, LLVMMDNodeInContext2, LLVMSetDLLStorageClass, LLVMValueAsMetadata,
};
use llvm_pass::llvm_sys::linker::LLVMLinkModules2;
use llvm_pass::llvm_sys::prelude::{
    LLVMBool, LLVMContextRef, LLVMMetadataRef, LLVMModuleRef, LLVMValueRef,
};

/// 新导入符号的链接策略。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct LinkOptions {
    /// 是否将新导入的可内部化定义收敛为 `Linkage::Internal`。
    pub(crate) internalize: bool,
}

impl LinkOptions {
    /// 保留 IR 中声明的原始链接属性。
    pub(crate) const PRESERVE: Self = Self { internalize: false };
    /// 将新导入的外部 / ODR / weak 定义收敛为内部链接。
    pub(crate) const INTERNALIZE: Self = Self { internalize: true };
}

/// 解析期间临时关闭 `DiscardValueNames`，Drop 时恢复。
struct DiscardValueNamesGuard {
    ctx_ref: LLVMContextRef,
    previous: LLVMBool,
}

impl DiscardValueNamesGuard {
    fn suspend(ctx_ref: LLVMContextRef) -> Self {
        let previous = unsafe { LLVMContextShouldDiscardValueNames(ctx_ref) };
        if previous != 0 {
            unsafe {
                LLVMContextSetDiscardValueNames(ctx_ref, 0);
            }
        }
        Self { ctx_ref, previous }
    }
}

impl Drop for DiscardValueNamesGuard {
    fn drop(&mut self) {
        if self.previous != 0 {
            unsafe {
                LLVMContextSetDiscardValueNames(self.ctx_ref, self.previous);
            }
        }
    }
}

/// 解析 LLVM IR 文本为独立模块，并同步 triple / data layout / debug info。
fn parse_ir_module<'ctx>(
    context: ContextRef<'ctx>,
    target_module: &Module<'ctx>,
    ir_str: impl Into<String>,
) -> Result<Module<'ctx>, String> {
    let mut ir_buf = ir_str.into();
    // MemoryBuffer::create_from_memory_range 要求底层缓冲区以 '\0' 结尾。
    ir_buf.push('\0');
    let ir_bytes = &ir_buf.as_bytes()[..ir_buf.len() - 1];
    let mem_buf = MemoryBuffer::create_from_memory_range(ir_bytes, "obf_ir");

    let ctx_ref = unsafe { LLVMGetModuleContext(target_module.as_mut_ptr()) };
    let _discard_guard = DiscardValueNamesGuard::suspend(ctx_ref);
    let src_mod = context
        .create_module_from_ir(mem_buf)
        .map_err(|err| format!("解析临时 IR 模块失败: {}", err))?;
    drop(_discard_guard);

    src_mod.strip_debug_info();
    let target_triple = target_module.get_triple();
    let src_triple = src_mod.get_triple();
    // rs2ir 生成的模块按编译期 target 固化了 usize 宽度与结构布局；
    // 与宿主模块不一致时强行覆盖 triple/DataLayout 会产出布局错误的 IR，必须拒绝链接。
    if !target_triple.as_str().to_bytes().is_empty()
        && !src_triple.as_str().to_bytes().is_empty()
        && target_triple.as_str() != src_triple.as_str()
    {
        return Err(format!(
            "临时 IR 目标三元组 ({}) 与宿主模块 ({}) 不一致，已跳过链接",
            src_triple.as_str().to_string_lossy(),
            target_triple.as_str().to_string_lossy()
        ));
    }
    let target_layout = target_module.get_data_layout();
    {
        let src_layout = src_mod.get_data_layout();
        if !target_layout.as_str().to_bytes().is_empty()
            && !src_layout.as_str().to_bytes().is_empty()
            && target_layout.as_str() != src_layout.as_str()
        {
            return Err(format!(
                "临时 IR DataLayout ({}) 与宿主模块 ({}) 不一致，已跳过链接",
                src_layout.as_str().to_string_lossy(),
                target_layout.as_str().to_string_lossy()
            ));
        }
    }
    src_mod.set_triple(&target_triple);
    src_mod.set_data_layout(&target_layout);
    drop(target_layout);
    Ok(src_mod)
}

/// 为缺少 `!guid` 的非声明全局值补 GUID。
///
/// ThinLTO 的 `GlobalValue::getGUID()` 要求定义已分配 GUID，否则 release 构建
/// 可能 SIGSEGV 或报 `expected function definition X to have an associated value info`。
unsafe fn ensure_guid_metadata(ctx_ref: LLVMContextRef, value_ref: LLVMValueRef, kind: u32) {
    unsafe {
        if !LLVMGetMetadata(value_ref, kind).is_null() {
            return;
        }
        let mut name_len = 0usize;
        let name_ptr = llvm_pass::llvm_sys::core::LLVMGetValueName2(value_ref, &mut name_len);
        if name_ptr.is_null() || name_len == 0 {
            return;
        }
        let name = std::slice::from_raw_parts(name_ptr as *const u8, name_len);
        let guid = guid_for_name(name);
        let i64_ty = LLVMInt64TypeInContext(ctx_ref);
        if i64_ty.is_null() {
            return;
        }
        let constant = LLVMConstInt(i64_ty, guid, 0);
        if constant.is_null() {
            return;
        }
        let md = LLVMValueAsMetadata(constant);
        if md.is_null() {
            return;
        }
        let mut ops: [LLVMMetadataRef; 1] = [md];
        let node = LLVMMDNodeInContext2(ctx_ref, ops.as_mut_ptr(), 1);
        if !node.is_null() {
            LLVMGlobalSetMetadata(value_ref, kind, node);
        }
    }
}

/// FNV-1a 64：同名在各 CGU 得到相同 GUID，保证 ThinLTO 跨模块匹配。
fn guid_for_name(name: &[u8]) -> u64 {
    let mut guid: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in name {
        guid ^= u64::from(byte);
        guid = guid.wrapping_mul(0x0000_0100_0000_01b3);
    }
    if guid == 0 { 1 } else { guid }
}

/// 收集缺少 `!guid` 元数据的新定义名称（函数与全局变量）。
fn collect_missing_guid_names(src_mod: &Module<'_>, guid_kind: u32) -> Vec<String> {
    let mut needs_guid = Vec::new();
    unsafe {
        for func in src_mod.get_functions() {
            if func.count_basic_blocks() == 0 {
                continue;
            }
            if let Ok(name) = func.get_name().to_str()
                && LLVMGetMetadata(func.as_value_ref(), guid_kind).is_null()
            {
                needs_guid.push(name.to_owned());
            }
        }
        for global in src_mod.get_globals() {
            if global.get_initializer().is_none() {
                continue;
            }
            if let Ok(name) = global.get_name().to_str()
                && LLVMGetMetadata(global.as_value_ref(), guid_kind).is_null()
            {
                needs_guid.push(name.to_owned());
            }
        }
    }
    needs_guid
}

fn should_internalize_linkage(linkage: Linkage) -> bool {
    matches!(
        linkage,
        Linkage::External
            | Linkage::LinkOnceODR
            | Linkage::WeakODR
            | Linkage::LinkOnceAny
            | Linkage::WeakAny
    )
}

/// 收集需要收敛为内部链接的新导入定义名称。
fn collect_internalize_targets(
    src_mod: &Module<'_>,
    target_module: &Module<'_>,
) -> (Vec<String>, Vec<String>) {
    let mut functions = Vec::new();
    let mut globals = Vec::new();
    unsafe {
        for func in src_mod.get_functions() {
            if func.count_basic_blocks() > 0
                && should_internalize_linkage(func.get_linkage())
                && let Ok(name) = func.get_name().to_str()
                && target_module
                    .get_function(name)
                    .is_none_or(|f| f.count_basic_blocks() == 0)
            {
                functions.push(name.to_owned());
            }
        }
        for gv in src_mod.get_globals() {
            if gv.get_initializer().is_some()
                && should_internalize_linkage(gv.get_linkage())
                && let Ok(name) = gv.get_name().to_str()
                && target_module
                    .get_global(name)
                    .is_none_or(|g| g.get_initializer().is_none())
            {
                globals.push(name.to_owned());
            }
        }
    }
    (functions, globals)
}

/// 链接源模块到宿主模块；`LLVMLinkModules2` 接管并销毁源模块。
fn link_modules_owned(target_module: &Module<'_>, src_mod: Module<'_>) -> Result<(), String> {
    let dst_ref: LLVMModuleRef = target_module.as_mut_ptr();
    unsafe {
        let src_ref: LLVMModuleRef = src_mod.as_mut_ptr();
        // LLVMLinkModules2 接管并销毁 src_ref，forget 避免 inkwell Drop 二次释放。
        std::mem::forget(src_mod);
        let link_err: LLVMBool = LLVMLinkModules2(dst_ref, src_ref);
        if link_err != 0 {
            return Err("LLVMLinkModules2 链接到宿主模块失败".to_owned());
        }
    }
    Ok(())
}

fn apply_missing_guids(
    target_module: &Module<'_>,
    ctx_ref: LLVMContextRef,
    needs_guid: &[String],
    guid_kind: u32,
) {
    unsafe {
        for name in needs_guid {
            if let Some(func) = target_module.get_function(name) {
                ensure_guid_metadata(ctx_ref, func.as_value_ref(), guid_kind);
            } else if let Some(global) = target_module.get_global(name) {
                ensure_guid_metadata(ctx_ref, global.as_value_ref(), guid_kind);
            }
        }
    }
}

fn apply_internalize(target_module: &Module<'_>, functions: &[String], globals: &[String]) {
    for name in functions {
        if let Some(func) = target_module.get_function(name) {
            func.set_linkage(Linkage::Internal);
            unsafe {
                LLVMSetDLLStorageClass(
                    func.as_value_ref(),
                    LLVMDLLStorageClass::LLVMDefaultStorageClass,
                );
            }
        }
    }
    for name in globals {
        if let Some(gv) = target_module.get_global(name) {
            gv.set_linkage(Linkage::Internal);
            unsafe {
                LLVMSetDLLStorageClass(
                    gv.as_value_ref(),
                    LLVMDLLStorageClass::LLVMDefaultStorageClass,
                );
            }
        }
    }
}

/// 将 LLVM IR 文本解析并链接到 `target_module`。
pub(crate) fn link_ir_to_module(
    target_module: &Module<'_>,
    ir_str: impl Into<String>,
    options: LinkOptions,
) -> Result<(), String> {
    let ir_str = ir_str.into();
    if ir_str.trim().is_empty() {
        return Ok(());
    }

    let context = target_module.get_context();
    let src_mod = parse_ir_module(context, target_module, ir_str)?;

    let ctx_ref = unsafe { LLVMGetModuleContext(target_module.as_mut_ptr()) };
    let guid_kind = unsafe { LLVMGetMDKindIDInContext(ctx_ref, c"guid".as_ptr(), 4) };
    let needs_guid = collect_missing_guid_names(&src_mod, guid_kind);

    let (internalize_functions, internalize_globals) = if options.internalize {
        collect_internalize_targets(&src_mod, target_module)
    } else {
        (Vec::new(), Vec::new())
    };

    link_modules_owned(target_module, src_mod)?;

    // 必须在链接之后补齐，此时值已合并进宿主模块。
    apply_missing_guids(target_module, ctx_ref, &needs_guid, guid_kind);

    if options.internalize {
        apply_internalize(target_module, &internalize_functions, &internalize_globals);
    }

    Ok(())
}
