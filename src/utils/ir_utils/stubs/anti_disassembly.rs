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

/// 反反汇编模板临时工程额外依赖；`red-zone-safety` 必须固定启用。
const ANTI_DISASSEMBLY_DEP: &str =
    r#"anti-disassembly = { version = "0.1.0", features = ["red-zone-safety"] }"#;

/// 为每个注入点编译一个独立的随机模板函数，返回 IR 与对应函数符号名。
///
/// `specs` 中每项为 `(count, garbage)`；模板函数按 `specs` 顺序生成，
/// 返回的符号名与 `specs` 下标一一对应。
pub(crate) fn anti_disassembly_markers_ir(
    arch: &str,
    specs: &[(u8, u8)],
) -> Result<(String, Vec<String>), String> {
    if specs.is_empty() {
        return Err("anti-disassembly 模板规格不能为空".to_owned());
    }
    if !matches!(arch, "x86" | "x86_64") {
        return Err(format!("anti-disassembly 不支持目标架构 '{arch}'"));
    }

    let batch = super::next_symbol_seq();
    let mut names = Vec::with_capacity(specs.len());
    let mut code = String::with_capacity(128 + specs.len() * 192);
    let _ = writeln!(code, "use anti_disassembly::anti_disassembly;");
    for (idx, &(count, garbage)) in specs.iter().enumerate() {
        let name = format!("__ollvm_anti_{batch}_{idx}");
        names.push(name.clone());
        // 每个模板使用独立 link_section：随机汇编恰好相同的情况下，阻止 LLVM
        // MergeFunctions 将模板合并为 alias，否则后续无法按唯一符号名内联。
        let _ = write!(
            code,
            r#"
#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.ollvm_anti_{batch}_{idx}")]
pub extern "C" fn {name}() {{
    anti_disassembly!(count = {count}, garbage = {garbage}, arch = "{arch}");
}}
"#
        );
    }

    let ir = super::super::rs2ir::compile_ir_unit(&[code], ANTI_DISASSEMBLY_DEP)?;
    Ok((ir, names))
}
