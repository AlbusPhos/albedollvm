// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/link.rs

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
use llvm_pass::llvm_sys::prelude::{LLVMBool, LLVMModuleRef};
use llvm_pass::llvm_sys::prelude::{LLVMContextRef, LLVMMetadataRef, LLVMValueRef};

/// 记录本次从外部 IR 成功导入宿主模块的新增定义符号
#[derive(Debug, Default)]
pub struct LinkedIrReport {
    pub functions: Vec<String>,
    pub globals: Vec<String>,
}

/// 与符号名绑定的稳定 GUID（FNV-1a 64）。
///
/// 同一符号名在每个 CGU 中都会得到相同的值，因此 ThinLTO 的跨模块匹配保持一致。
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// 为缺少 `!guid` 元数据的非声明全局值补一个 GUID。
///
/// LLVM 的 ThinLTO 摘要索引会调用 `GlobalValue::getGUID()`，该函数要求**非声明**
/// 的全局值已经通过 `!guid` 元数据（或读入位码时的 GUID 表）分配 GUID；否则在
/// release 构建下会解引用空的 optional（未定义行为，表现为随机 SIGSEGV，或在
/// 摘要写出时报 `expected function definition X to have an associated value info`）。
///
/// `compiler_builtins::mem` 的 `memcmp` / `bcmp` 等 `#[no_mangle]` 定义本身不带
/// `!guid`，链接进 `-C linker-plugin-lto` 模块后必须补齐。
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
        let mut guid = fnv1a64(name);
        if guid == 0 {
            guid = 1;
        }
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

/// 将一段 LLVM IR 文本解析并链接到 `target_module` 中。
///
/// - `ir_str`: 完整的 LLVM IR 文本（内部会自动处理 `\0` 结尾，传入 owned `String` 可零拷贝复用）
/// - `internalize`: 是否将本次新导入的非内部符号收敛为 `Linkage::Internal` 并重置 `DLLStorageClass`
pub fn link_ir_to_module(
    target_module: &Module<'_>,
    ir_str: impl Into<String>,
    internalize: bool,
) -> Result<LinkedIrReport, String> {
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

    let mut ir_buf = ir_str.into();
    if ir_buf.trim().is_empty() {
        return Ok(LinkedIrReport::default());
    }

    // LLVM MemoryBuffer::create_from_memory_range 要求切片紧随字节为 '\0'
    ir_buf.push('\0');
    let ir_bytes = &ir_buf.as_bytes()[..ir_buf.len() - 1];
    let mem_buf = MemoryBuffer::create_from_memory_range(ir_bytes, "obf_ir");

    let context = target_module.get_context();
    let dst_ref: LLVMModuleRef = target_module.as_mut_ptr();

    let src_mod = unsafe {
        let ctx_ref = LLVMGetModuleContext(dst_ref);
        let prev_discard = LLVMContextShouldDiscardValueNames(ctx_ref);
        if prev_discard != 0 {
            LLVMContextSetDiscardValueNames(ctx_ref, 0);
        }
        let parse_res = context.create_module_from_ir(mem_buf);
        if prev_discard != 0 {
            LLVMContextSetDiscardValueNames(ctx_ref, prev_discard);
        }
        parse_res.map_err(|err| format!("解析临时 IR 模块失败: {}", err))?
    };

    // 剥离调试元数据并同步目标三元组与数据布局
    src_mod.strip_debug_info();
    src_mod.set_triple(&target_module.get_triple());
    src_mod.set_data_layout(&target_module.get_data_layout());

    let ctx_ref = unsafe { LLVMGetModuleContext(dst_ref) };
    let guid_kind = unsafe { LLVMGetMDKindIDInContext(ctx_ref, c"guid".as_ptr(), 4) };

    // 链接前记录「非声明且缺少 !guid」的定义名，链接后为它们补 GUID。
    let mut needs_guid: Vec<String> = Vec::new();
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

    let mut report = LinkedIrReport::default();
    if internalize {
        for func in src_mod.get_functions() {
            if func.count_basic_blocks() > 0
                && should_internalize_linkage(func.get_linkage())
                && let Ok(name) = func.get_name().to_str()
                && target_module
                    .get_function(name)
                    .is_none_or(|f| f.count_basic_blocks() == 0)
            {
                report.functions.push(name.to_owned());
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
                report.globals.push(name.to_owned());
            }
        }
    }

    unsafe {
        let src_ref: LLVMModuleRef = src_mod.as_mut_ptr();
        // LLVMLinkModules2 会接管并销毁 src_ref，必须 forget 避免 inkwell Drop 二次释放
        std::mem::forget(src_mod);
        let link_err: LLVMBool = LLVMLinkModules2(dst_ref, src_ref);
        if link_err != 0 {
            return Err("LLVMLinkModules2 链接到宿主模块失败".to_owned());
        }
    }

    // 为缺少 GUID 的导入定义补齐（必须在链接之后，值已经合并进宿主模块）。
    unsafe {
        for name in &needs_guid {
            if let Some(func) = target_module.get_function(name) {
                ensure_guid_metadata(ctx_ref, func.as_value_ref(), guid_kind);
            } else if let Some(global) = target_module.get_global(name) {
                ensure_guid_metadata(ctx_ref, global.as_value_ref(), guid_kind);
            }
        }
    }

    if internalize {
        for name in &report.functions {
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
        for name in &report.globals {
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

    Ok(report)
}
