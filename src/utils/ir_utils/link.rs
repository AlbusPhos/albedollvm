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
        // SAFETY: ctx_ref 是调用方传入的当前存活 LLVMContext 指针；只读查询值名丢弃开关。
        let previous = unsafe { LLVMContextShouldDiscardValueNames(ctx_ref) };
        if previous != 0 {
            // SAFETY: 同一存活上下文；仅临时关闭值名丢弃，Drop 时按 previous 恢复。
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
            // SAFETY: self.ctx_ref 在 guard 生命周期内保持存活；恢复进入前保存的开关值。
            unsafe {
                LLVMContextSetDiscardValueNames(self.ctx_ref, self.previous);
            }
        }
    }
}

/// 解析 LLVM IR 文本为独立模块，调用 `strip_debug_info()` 剥离调试信息，
/// 并在校验 triple / data layout 一致后同步为宿主模块的值。
fn parse_ir_module<'ctx>(
    context: ContextRef<'ctx>,
    target_module: &Module<'ctx>,
    ir_str: impl Into<String>,
) -> Result<Module<'ctx>, String> {
    let mut ir_buf: String = ir_str.into();
    // MemoryBuffer 不要求 len 内含 NUL，但 LLVM 解析边界读取需要底层分配末尾存在 '\0'；
    // 切回原始字节长度，避免 NUL 进入 IR 文本。
    ir_buf.push('\0');
    let ir_bytes = &ir_buf.as_bytes()[..ir_buf.len() - 1];
    let mem_buf = MemoryBuffer::create_from_memory_range(ir_bytes, "obf_ir");

    // SAFETY: target_module 是当前存活的宿主模块引用；只读获取其所属上下文指针。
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
///
/// # Safety
/// `ctx_ref` 必须是当前存活的 `LLVMContext`，且 `value_ref` 是同一上下文中存活、
/// 非空的 `GlobalObject`（函数或全局变量）定义；`kind` 须为已注册的元数据种类 ID，
/// `file_name` 在调用期间有效。函数仅在缺失时向该值附加 `!guid` 元数据，不修改常量池。
unsafe fn ensure_guid_metadata(
    ctx_ref: LLVMContextRef,
    value_ref: LLVMValueRef,
    kind: u32,
    file_name: &[u8],
    local_linkage: bool,
) {
    // SAFETY: 调用方保证 value_ref 与 ctx_ref 属于同一存活上下文且为 GlobalObject 定义；
    // 缺失元数据时仅向该值写入新建节点，不触碰常量池唯一化表。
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
        let guid = guid_for_global(name, local_linkage, file_name);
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

/// 按 LLVM `GlobalValue::getGlobalIdentifier` 语义计算 GUID：
/// 外部链接取本地名称 MD5 低 64 位；`Internal` / `Private` 先拼接源文件名与非空判定后的
/// 分隔符 `;`，并去除名称前导 `\x01`。
fn guid_for_global(name: &[u8], local_linkage: bool, file_name: &[u8]) -> u64 {
    let name = name.strip_prefix(b"\x01").unwrap_or(name);
    if !local_linkage {
        return guid_for_name(name);
    }
    let mut identifier = Vec::with_capacity(file_name.len() + 1 + name.len());
    if file_name.is_empty() {
        identifier.extend_from_slice(b"<unknown>");
    } else {
        identifier.extend_from_slice(file_name);
    }
    identifier.push(b';');
    identifier.extend_from_slice(name);
    guid_for_name(&identifier)
}

/// LLVM `getGUIDAssumingExternalLinkage` 对全局标识串取 `MD5Hash`：前 8 字节按小端解释为 u64。
///
/// LLVM 的 `Result.low()` 直接读取前 8 字节小端，不对 0 做映射。
fn guid_for_name(name: &[u8]) -> u64 {
    let digest = md5(name);
    u64::from_le_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ])
}

/// 标准 MD5（RFC 1321），返回值按摘要字节序排列。
fn md5(input: &[u8]) -> [u8; 16] {
    const SHIFTS: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76a_a478,
        0xe8c7_b756,
        0x2420_70db,
        0xc1bd_ceee,
        0xf57c_0faf,
        0x4787_c62a,
        0xa830_4613,
        0xfd46_9501,
        0x6980_98d8,
        0x8b44_f7af,
        0xffff_5bb1,
        0x895c_d7be,
        0x6b90_1122,
        0xfd98_7193,
        0xa679_438e,
        0x49b4_0821,
        0xf61e_2562,
        0xc040_b340,
        0x265e_5a51,
        0xe9b6_c7aa,
        0xd62f_105d,
        0x0244_1453,
        0xd8a1_e681,
        0xe7d3_fbc8,
        0x21e1_cde6,
        0xc337_07d6,
        0xf4d5_0d87,
        0x455a_14ed,
        0xa9e3_e905,
        0xfcef_a3f8,
        0x676f_02d9,
        0x8d2a_4c8a,
        0xfffa_3942,
        0x8771_f681,
        0x6d9d_6122,
        0xfde5_380c,
        0xa4be_ea44,
        0x4bde_cfa9,
        0xf6bb_4b60,
        0xbebf_bc70,
        0x289b_7ec6,
        0xeaa1_27fa,
        0xd4ef_3085,
        0x0488_1d05,
        0xd9d4_d039,
        0xe6db_99e5,
        0x1fa2_7cf8,
        0xc4ac_5665,
        0xf429_2244,
        0x432a_ff97,
        0xab94_23a7,
        0xfc93_a039,
        0x655b_59c3,
        0x8f0c_cc92,
        0xffef_f47d,
        0x8584_5dd1,
        0x6fa8_7e4f,
        0xfe2c_e6e0,
        0xa301_4314,
        0x4e08_11a1,
        0xf753_7e82,
        0xbd3a_f235,
        0x2ad7_d2bb,
        0xeb86_d391,
    ];

    let mut message = Vec::with_capacity((input.len() + 9).div_ceil(64) * 64);
    message.extend_from_slice(input);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&(input.len() as u64).wrapping_mul(8).to_le_bytes());

    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xefcd_ab89;
    let mut c0: u32 = 0x98ba_dcfe;
    let mut d0: u32 = 0x1032_5476;

    for chunk in message.as_chunks::<64>().0 {
        let mut words = [0u32; 16];
        for (index, word) in words.iter_mut().enumerate() {
            let offset = index * 4;
            *word = u32::from_le_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }

        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for index in 0..64 {
            let (f, g) = match index {
                0..=15 => ((b & c) | (!b & d), index),
                16..=31 => ((d & b) | (!d & c), (5 * index + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * index + 5) % 16),
                _ => (c ^ (b | !d), (7 * index) % 16),
            };
            let next = f
                .wrapping_add(a)
                .wrapping_add(K[index])
                .wrapping_add(words[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(next.rotate_left(SHIFTS[index]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut digest = [0u8; 16];
    digest[0..4].copy_from_slice(&a0.to_le_bytes());
    digest[4..8].copy_from_slice(&b0.to_le_bytes());
    digest[8..12].copy_from_slice(&c0.to_le_bytes());
    digest[12..16].copy_from_slice(&d0.to_le_bytes());
    digest
}

/// 在链接前为源模块的函数与全局变量定义直接写入 `!guid`。
///
/// 链接器可能重命名或合并定义，链接后按名称回查会漏补或命中错误对象；
/// 直接在源值上设置可随 IRMover 一并搬运。`LLVMGlobalSetMetadata` 仅接受
/// `GlobalObject`（函数 / 全局变量），`GlobalAlias` 不在 C API 覆盖范围内。
fn ensure_definition_guids(src_mod: &Module<'_>, ctx_ref: LLVMContextRef, guid_kind: u32) {
    let file_name = src_mod.get_source_file_name().to_bytes();
    // SAFETY: 迭代器与原始值引用均源自调用方传入的存活 Module，调用期间不释放模块；
    // ensure_guid_metadata 仅向同上下文 GlobalObject 补充元数据，不修改常量池。
    unsafe {
        for func in src_mod.get_functions() {
            if func.count_basic_blocks() > 0 {
                let local = matches!(func.get_linkage(), Linkage::Internal | Linkage::Private);
                ensure_guid_metadata(ctx_ref, func.as_value_ref(), guid_kind, file_name, local);
            }
        }
        for global in src_mod.get_globals() {
            if global.get_initializer().is_some() {
                let local = matches!(global.get_linkage(), Linkage::Internal | Linkage::Private);
                ensure_guid_metadata(ctx_ref, global.as_value_ref(), guid_kind, file_name, local);
            }
        }
    }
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
    (functions, globals)
}

/// 链接源模块到宿主模块；`LLVMLinkModules2` 接管并销毁源模块。
fn link_modules_owned(target_module: &Module<'_>, src_mod: Module<'_>) -> Result<(), String> {
    let dst_ref: LLVMModuleRef = target_module.as_mut_ptr();
    // SAFETY: dst_ref 来自调用方持有的存活宿主模块；src_mod 通过 forget 交出所有权，
    // 由 LLVMLinkModules2 接管并在成功或失败时销毁，避免 inkwell Drop 二次释放。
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

fn apply_internalize(target_module: &Module<'_>, functions: &[String], globals: &[String]) {
    for name in functions {
        if let Some(func) = target_module.get_function(name) {
            func.set_linkage(Linkage::Internal);
            // SAFETY: func 是宿主模块中存活的 FunctionValue，刚设为内部链接；仅写 DLL 存储类。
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
            // SAFETY: gv 是宿主模块中存活的 GlobalVariable，刚设为内部链接；仅写 DLL 存储类。
            unsafe {
                LLVMSetDLLStorageClass(
                    gv.as_value_ref(),
                    LLVMDLLStorageClass::LLVMDefaultStorageClass,
                );
            }
        }
    }
}

/// 将 LLVM IR 文本解析并链接到 `target_module`，成功后按 `options` 收敛链接属性。
///
/// 空 IR 直接返回 `Ok(())` 且不修改模块；解析、布局/triple 校验或链接失败返回错误，
/// 链接失败时目标模块可能已被部分改写，调用方应保守作废分析。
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

    // SAFETY: target_module 是调用方持有的存活宿主模块；只读获取其所属上下文指针。
    let ctx_ref = unsafe { LLVMGetModuleContext(target_module.as_mut_ptr()) };
    // SAFETY: ctx_ref 属于同一存活上下文；字面量 `guid` 长度 4 有效，仅注册并取回元数据种类 ID。
    let guid_kind = unsafe { LLVMGetMDKindIDInContext(ctx_ref, c"guid".as_ptr(), 4) };
    ensure_definition_guids(&src_mod, ctx_ref, guid_kind);

    let (internalize_functions, internalize_globals) = if options.internalize {
        collect_internalize_targets(&src_mod, target_module)
    } else {
        (Vec::new(), Vec::new())
    };

    link_modules_owned(target_module, src_mod)?;

    if options.internalize {
        apply_internalize(target_module, &internalize_functions, &internalize_globals);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md5_hex(data: &[u8]) -> String {
        md5(data).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn md5_matches_standard_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"message digest"),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
        assert_eq!(
            md5_hex(b"abcdefghijklmnopqrstuvwxyz"),
            "c3fcd3d76192e4007dfb496cca67e13b"
        );
        assert_eq!(
            md5_hex(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"),
            "d174ab98d277d9f5a5611c2c9f419d9f"
        );
        assert_eq!(
            md5_hex(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            ),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn guid_matches_llvm_md5_low_word() {
        assert_eq!(
            guid_for_name(b"_llvm_bytes_0_13149617199209105036"),
            3_744_556_924_638_689_206
        );
        assert_eq!(
            guid_for_name(b""),
            u64::from_le_bytes(md5(b"")[..8].try_into().expect("MD5 摘要固定 16 字节"))
        );
        assert_eq!(
            guid_for_name(b"abc"),
            u64::from_le_bytes(md5(b"abc")[..8].try_into().expect("MD5 摘要固定 16 字节"))
        );
        assert_eq!(
            guid_for_global(b"foo", false, b"mod.rs"),
            guid_for_name(b"foo")
        );
        assert_eq!(
            guid_for_global(b"foo", true, b"mod.rs"),
            guid_for_name(b"mod.rs;foo")
        );
        assert_eq!(
            guid_for_global(b"foo", true, b""),
            guid_for_name(b"<unknown>;foo")
        );
        assert_eq!(
            guid_for_global(b"\x01foo", false, b""),
            guid_for_name(b"foo")
        );
    }
}
