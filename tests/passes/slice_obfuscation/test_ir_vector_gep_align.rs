// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_vector_gep_align.rs

//
// 场景：向量下标 GEP 的结果是 <N x ptr>，extractelement 之后的 load
// 必须纳入对齐降级。level 2 Lazy 堆不能留下 align 16。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i8 @{name}(");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest[1..]
        .find("\ndefine ")
        .map_or(rest.len(), |offset| offset + 1);
    &rest[..end]
}

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [slice_obfuscation]
        enabled = true
        stack_budget = 0
        other_pct = 0
        other_level = 2

        [[slice_obfuscation.rules]]
        name = "VectorGepAlign"
        min_len = 8
        max_len = 32
        substr = ["sk-live-"]
        level = 2
    "#;

    let (ir, logs) = common::run_opt(
        "slice_obfuscation",
        "vector_gep_align.ll",
        "so,verify",
        toml,
    );

    assert!(
        logs.contains("发现 1 个待混淆常量数组"),
        "向量 GEP 应仍可混淆，日志：\n{logs}"
    );
    let body = func_region(&ir, "vector_index_gep");
    assert!(
        body.contains("extractelement"),
        "extractelement 应保留：\n{body}"
    );
    assert!(
        body.contains("load i8, ptr") && !body.contains("align 16"),
        "向量 GEP 后再 extractelement 的 load 不得保留 align 16：\n{body}"
    );
    assert!(!ir.contains("sk-live-0123456"), "明文常量应被抹除：\n{ir}");
}
