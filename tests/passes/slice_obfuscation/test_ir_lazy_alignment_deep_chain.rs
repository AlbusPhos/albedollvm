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
        level = 2
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "lazy_align_deep.ll", "so,verify", toml);

    assert!(
        logs.contains("发现 1 个待混淆常量数组"),
        "应命中常量数组规则，日志：\n{logs}"
    );
    // 运行期解密桩自身也包含内存操作，只按样本特征过滤出宿主模块里的四处访问。
    for line in ir.lines() {
        let is_sample_access = (line.contains("load i8, ptr") && !line.contains("!range"))
            || (line.contains("llvm.memcpy") && line.contains("i64 4, i1 false"))
            || (line.contains("llvm.memset") && line.contains("i64 4, i1 false"))
            || (line.contains("atomicrmw add ptr") && line.contains("i8 1 monotonic"))
            || (line.contains("cmpxchg ptr") && line.contains("i8 0, i8 1 monotonic"));
        if is_sample_access && !line.trim_start().starts_with("declare") {
            assert!(
                !line.contains("align 16"),
                "Lazy 路径不得保留 align 16：{line}"
            );
        }
    }
}
