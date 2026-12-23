// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_ir_named_struct.rs

//
// 场景：具名结构体初始化器必须按原类型重建。匿名结构体常量与 %struct.S 不匹配，
// 写入会触发 initializer type does not match。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [remove_leak]
        enabled = true
        enable_builtins = true
    "#;

    let (ir, logs) = common::run_opt("remove_leak", "named_struct.ll", "rl,verify", toml);

    assert!(
        logs.contains("已清理 1 个敏感字符串常量。"),
        "具名结构体中的路径应被擦除，日志：\n{logs}"
    );
    assert!(
        ir.contains("%struct.S = type { i32, [16 x i8] }"),
        "具名结构体类型定义必须保留：\n{ir}"
    );
    assert!(
        ir.contains("@named = internal constant %struct.S {"),
        "初始化器必须仍是具名 %struct.S，不能退化为匿名结构体：\n{ir}"
    );
    assert!(!ir.contains("src/hidden/a.rs"), "路径原文必须消失：\n{ir}");
    assert!(ir.contains("i32 7"), "非字符串字段必须保持不变：\n{ir}");
}
