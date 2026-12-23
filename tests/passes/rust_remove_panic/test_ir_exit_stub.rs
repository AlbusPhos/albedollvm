// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_exit_stub.rs

//
// 场景：已有 `declare void @exit()` 与预期签名不兼容时，专有符号必须是
// internal 定义，函数体调用 `llvm.trap`，不能留下无函数体声明，也不调用原 exit。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = true
        mode = "exit"
        exit_code = 1
    "#;

    let (ir, logs) = common::run_opt(
        "rust_remove_panic",
        "exit_incompatible.ll",
        "rp,verify",
        toml,
    );

    assert!(logs.contains("类型不兼容"), "应记录不兼容告警:\n{logs}");
    assert!(
        ir.contains("define internal void @albedollvm.exit(i32"),
        "专有符号应为 internal 定义:\n{ir}"
    );
    assert!(
        ir.contains("call void @llvm.trap()"),
        "专有定义的函数体应调用 llvm.trap:\n{ir}"
    );
    assert!(
        ir.contains("call void @albedollvm.exit(i32 1)"),
        "调用点应进入专有定义:\n{ir}"
    );
    assert!(
        !ir.contains("declare void @albedollvm.exit"),
        "不得留下无函数体的专有声明:\n{ir}"
    );
    assert!(
        !ir.contains("call void @exit("),
        "不得假装调用不兼容的 libc exit:\n{ir}"
    );
}
