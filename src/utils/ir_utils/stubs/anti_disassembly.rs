// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/stubs/anti_disassembly.rs

//! `anti_disassembly` 模板函数源码生成与编译。

use std::fmt::Write as _;

/// 反反汇编模板临时工程额外依赖；`red-zone-safety` 必须固定启用
/// （在 x86_64 目标上保护 red zone，对其他架构无影响）。
const ANTI_DISASSEMBLY_DEP: &str =
    r#"anti-disassembly = { version = "0.1.2", features = ["red-zone-safety"] }"#;

/// 为 `specs` 中每个 `(count, garbage)` 规格生成随机模板函数，并在单个临时工程中批量编译为 IR。
///
/// 返回 IR 文本与按 `specs` 下标一一对应的符号名；调用方 Pass 会按规格池化复用模板，
/// 不是为每个注入点独立编译。
pub(crate) fn anti_disassembly_markers_ir(
    arch: &str,
    specs: &[(u8, u8)],
) -> Result<(String, Vec<String>), String> {
    if specs.is_empty() {
        return Err("anti-disassembly 模板规格不能为空".to_owned());
    }
    if !matches!(arch, "x86" | "x86_64" | "aarch64") {
        return Err(format!("anti-disassembly 不支持目标架构 '{arch}'"));
    }

    let batch = super::next_symbol_seq();
    let mut names = Vec::with_capacity(specs.len());
    let mut code = String::with_capacity(128 + specs.len() * 192);
    let _ = writeln!(code, "use anti_disassembly::anti_disassembly;");
    for (idx, &(count, garbage)) in specs.iter().enumerate() {
        let name = format!("__ollvm_anti_{batch}_{idx}");
        names.push(name.clone());
        // 不使用 link_section（Mach-O 不接受 ".text.xxx" 写法）：完全相同模板可能被
        // rustc 的 O3+LTO 管线经 LLVM MergeFunctions 合并成 alias，由 Pass 解析别名处理。
        let _ = write!(
            code,
            r#"
#[unsafe(no_mangle)]
pub extern "C" fn {name}() {{
    anti_disassembly!(count = {count}, garbage = {garbage}, arch = "{arch}");
}}
"#
        );
    }

    let ir = super::super::rs2ir::compile_ir_unit(&[code], ANTI_DISASSEMBLY_DEP)?;
    Ok((ir, names))
}
