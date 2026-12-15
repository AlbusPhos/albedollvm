// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_full_sampling.rs

//
// 场景：`other_pct = 100` 全量抽样时，所有候选常量数组都必须被混淆。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [slice_obfuscation]
        enabled = true
        other_pct = 100
        other_level = 1
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "bytes.ll", "so,verify", toml);

    assert!(
        logs.contains("发现 6 个待混淆常量数组"),
        "全量抽样候选数量不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("常量数组混淆完成：成功替换 8 处指令引用，彻底抹除 5 个明文全局常量。"),
        "全量抽样替换统计不匹配，日志:\n{logs}"
    );
    assert!(!ir.contains("hello world"));
    assert!(!ir.contains("sk-live-0023456789abcdef1234"));
    assert!(ir.contains("sk-live-mutable-0123456789ab"));
}
