// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_exit_signature.rs

//
// 场景：模块已有同名但类型不同的 `@exit` 声明时，不得复用它并以错误函数类型
// 间接调用（UB）：
// - 兼容签名（i32 返回值 / 变参）按原声明类型调用，且不改动其属性；
// - 不兼容签名改用 internal 定义 `@albedollvm.exit(i32)`，函数体为 `llvm.trap`。

#[path = "../../common/mod.rs"]
mod common;

/// 返回声明行（不含属性组）的完整文本。
fn declare_line<'a>(ir: &'a str, needle: &str) -> &'a str {
    ir.lines()
        .find(|line| line.starts_with("declare") && line.contains(needle))
        .unwrap_or_else(|| panic!("未找到声明 {needle}:\n{ir}"))
}

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = true
        mode = "exit"
        exit_code = 233
    "#;

    // 1. `declare i32 @exit(i32)`：调用使用 i32 返回类型。
    let (ir, _) = common::run_opt("rust_remove_panic", "exit_i32_return.ll", "rp,verify", toml);
    assert!(
        ir.contains("call i32 @exit(i32 233)"),
        "应按原声明类型调用 @exit:\n{ir}"
    );
    let exit_decl = declare_line(&ir, "@exit(");
    assert!(
        !exit_decl.contains('#'),
        "@exit 的属性不得被改动: {exit_decl}"
    );
    assert!(
        !ir.contains("declare void @exit(i32)"),
        "不得伪造与已有声明冲突的同名声明:\n{ir}"
    );

    // 2. 变参 `declare void @exit(i32, ...)`：传入退出码，调用类型带变参。
    let (ir, _) = common::run_opt("rust_remove_panic", "exit_varargs.ll", "rp,verify", toml);
    assert!(
        ir.contains("call void (i32, ...) @exit(i32 233)"),
        "应按变参声明类型调用 @exit:\n{ir}"
    );
    let exit_decl = declare_line(&ir, "@exit(");
    assert!(
        !exit_decl.contains('#'),
        "@exit 的属性不得被改动: {exit_decl}"
    );

    // 3. `declare void @exit()`：无法传入退出码，改用带 llvm.trap 函数体的专有定义。
    let (ir, logs) = common::run_opt(
        "rust_remove_panic",
        "exit_incompatible.ll",
        "rp,verify",
        toml,
    );
    assert!(logs.contains("类型不兼容"), "应记录不兼容告警:\n{logs}");
    assert!(
        ir.contains("call void @albedollvm.exit(i32 233)"),
        "应调用专有定义:\n{ir}"
    );
    assert!(
        ir.contains("define internal void @albedollvm.exit(i32"),
        "专有符号应为 internal 定义:\n{ir}"
    );
    assert!(
        ir.contains("call void @llvm.trap()"),
        "专有定义的函数体应为 llvm.trap:\n{ir}"
    );
    assert!(
        !ir.contains("declare void @albedollvm.exit"),
        "不得留下无函数体的专有声明:\n{ir}"
    );
    // 原 @exit() 不再被引用，可能被后续 globaldce 删除；无论如何不得带新属性。
    assert!(
        !ir.contains("declare void @exit() #"),
        "原 @exit 声明的属性不得被改动:\n{ir}"
    );
    assert!(
        !ir.contains("call void @exit("),
        "不得以错误函数类型调用原 @exit:\n{ir}"
    );
}
