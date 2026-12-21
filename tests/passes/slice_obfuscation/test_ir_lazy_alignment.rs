// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_lazy_alignment.rs

//
// 场景：Lazy 堆缓冲区仅保证元素自然对齐（i8 为 1），经 GEP 派生链的
// 超对齐 Load/Store 与调用参数 align 属性必须降级，避免对齐假设 UB / SIGSEGV。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [slice_obfuscation]
        enabled = true
        stack_budget = 0
        other_pct = 0
        other_level = 1

        [[slice_obfuscation.rules]]
        name = "AlignSecret"
        min_len = 8
        max_len = 32
        substr = ["sk-live-"]
        level = 0
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "lazy_align.ll", "so,verify", toml);

    assert!(
        logs.contains("发现 1 个待混淆常量数组"),
        "应命中常量数组规则，日志：\n{logs}"
    );
    for line in ir.lines().filter(|line| line.contains("load i8, ptr")) {
        assert!(
            !line.contains("align 16"),
            "Lazy 路径的 load 不得保留 align 16：{line}"
        );
    }
    assert!(
        !ir.contains("declare void @consume(ptr align 16)"),
        "被调函数参数 align 属性应被降级：\n{ir}"
    );
    assert!(
        !ir.lines()
            .any(|line| line.contains("call void @consume(ptr align 16")),
        "调用点参数 align 属性应被降级：\n{ir}"
    );
    assert!(ir.contains("call void @consume(ptr "));
}
