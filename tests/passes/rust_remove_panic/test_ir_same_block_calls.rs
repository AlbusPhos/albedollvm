// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_same_block_calls.rs

//
// 场景：同一基本块两次调用同一 panic 符号。两处都必须改成终止调用，
// 不能在改写前面的 call 时删掉后面的调用点。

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
        "same_block_calls.ll",
        "rp,verify",
        toml,
    );

    assert!(
        logs.contains("阻断了 2 处 panic 调用"),
        "两处调用点都应计入统计:\n{logs}"
    );
    assert_eq!(
        ir.matches("call void @exit(i32 1)").count(),
        2,
        "两处都应变成终止调用，不能只剩一处:\n{ir}"
    );
    assert!(
        !ir.contains("call void @_ZN4core9panicking9panic_fmt"),
        "原 panic 调用不应残留:\n{ir}"
    );
}
