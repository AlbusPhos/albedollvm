// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_alloc_error.rs

//
// 场景：`handle_alloc_error` 与 no_mangle `__rust_alloc_error_handler` 都应被改写。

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

    let (ir, logs) = common::run_opt("rust_remove_panic", "alloc_error.ll", "rp,verify", toml);

    assert!(
        logs.contains("阻断了 2 处 panic 调用"),
        "两处分配失败入口都应改写:\n{logs}"
    );
    assert_eq!(
        ir.matches("call void @exit(i32 1)").count(),
        2,
        "两处都应变成终止调用:\n{ir}"
    );
    assert!(
        !ir.contains("call void @_ZN5alloc5alloc18handle_alloc_error"),
        "handle_alloc_error 调用应被改写:\n{ir}"
    );
    assert!(
        !ir.contains("call void @__rust_alloc_error_handler"),
        "no_mangle alloc error handler 调用应被改写:\n{ir}"
    );
}
