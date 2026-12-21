// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_ir_nul_terminator.rs

//
// 场景：自定义正则（如 `src/.*`）可匹配到字符串末尾的 NUL 终止符，擦除时必须保留 NUL 字节。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [remove_leak]
        enabled = true
        enable_builtins = false

        [[remove_leak.rules]]
        name = "CustomSrc"
        min_len = 1
        regex = 'src/.*'
    "#;

    let (ir, logs) = common::run_opt("remove_leak", "nul_terminator.ll", "rl,verify", toml);

    assert!(logs.contains("已清理 1 个敏感字符串常量。"));
    assert!(!ir.contains("src/abc"), "敏感内容应被擦除：\n{ir}");

    let line = ir
        .lines()
        .find(|line| line.contains("@src ="))
        .expect("应保留 @src 全局变量");
    let literal = line
        .split("c\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("应存在字符串字面量");
    assert_eq!(
        literal.len(),
        10,
        "7 个替换字母 + 转义 NUL 终止符，实际为 {literal}"
    );
    assert!(literal.ends_with(r#"\00"#), "NUL 终止符必须保留：{literal}");
}
