// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_store_escape.rs

//
// 场景：常量指针被作为值 store 到栈槽再经内存读回时，不应被扫描器当作
// 无法跟踪的派生链而跳过混淆（否则 `&str` 一类常见代码会保留明文常量）。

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
        other_level = 2

        [[slice_obfuscation.rules]]
        name = "StoreEscapeSecret"
        min_len = 8
        max_len = 32
        substr = ["sk-live-"]
        level = 2
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "store_escape.ll", "so,verify", toml);

    assert!(
        logs.contains("发现 1 个待混淆常量数组"),
        "store 指针逃逸不应导致常量跳过，日志：\n{logs}"
    );
    assert!(!ir.contains("sk-live-0123456"), "明文常量应被抹除：\n{ir}");
    assert!(
        ir.contains("store ptr %"),
        "store 指针逃逸指令应保留并替换为运行期指针：\n{ir}"
    );
}
