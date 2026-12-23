// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_lazy_alignment_deep_chain.rs

//
// 场景：对齐降级不得被指针派生链深度截断（>8 层 GEP/select/PHI），且
// memcpy/memset 的 align immarg 与 atomicrmw/cmpxchg 的 align 字段同样必须降级。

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
        name = "AlignDeepSecret"
        min_len = 8
        max_len = 32
        substr = ["sk-live-"]
        level = 0
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "lazy_align_deep.ll", "so,verify", toml);

    assert!(
        logs.contains("发现 1 个待混淆常量数组"),
        "应命中常量数组规则，日志：\n{logs}"
    );
    for line in ir.lines() {
        let is_mem_access = line.contains("load i8, ptr")
            || line.contains("llvm.memcpy")
            || line.contains("llvm.memset")
            || line.contains("atomicrmw")
            || line.contains("cmpxchg ptr");
        if is_mem_access && !line.trim_start().starts_with("declare") {
            assert!(
                !line.contains("align 16"),
                "Lazy 路径不得保留 align 16：{line}"
            );
        }
    }
    assert!(
        !ir.lines()
            .any(|line| line.contains("call void @llvm.memcpy") && line.contains("align 16")),
        "memcpy 的 align immarg 应被降级：\n{ir}"
    );
    assert!(
        !ir.lines()
            .any(|line| line.contains("call void @llvm.memset") && line.contains("align 16")),
        "memset 的 align immarg 应被降级：\n{ir}"
    );
}
