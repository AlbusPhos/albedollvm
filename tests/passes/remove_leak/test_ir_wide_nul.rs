// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_ir_wide_nul.rs

//
// 场景：16/32/64 位整数聚合只有序列中存在 0 码元时才按宽字符串擦除。
// 没有 NUL 的小整数数组必须保持原样；含 NUL 的 i16 宽字符串仍被擦除。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [remove_leak]
        enabled = true
        enable_builtins = false

        [[remove_leak.rules]]
        name = "MatchEverything"
        min_len = 1
        regex = '.*'
    "#;

    let (ir, logs) = common::run_opt("remove_leak", "wide_nul.ll", "rl,verify", toml);

    assert!(
        ir.contains("@no_nul = internal constant [4 x i32] [i32 115, i32 114, i32 99, i32 47]"),
        "无 NUL 的 i32 数组不得被改写：\n{ir}"
    );
    let wide = ir
        .lines()
        .find(|line| line.contains("@wide16_nul ="))
        .unwrap_or_else(|| panic!("应保留 @wide16_nul 全局：\n{ir}"));
    assert!(
        !wide.contains("i16 115, i16 114, i16 99, i16 47"),
        "含 NUL 的 i16 宽字符串应被擦除：{wide}"
    );
    assert!(
        wide.contains("i16 0"),
        "宽字符串的 NUL 码元必须保留：{wide}"
    );
    assert!(
        logs.contains("已清理 1 个敏感字符串常量。"),
        "只应擦除含 NUL 的宽字符串，日志：\n{logs}"
    );
}
