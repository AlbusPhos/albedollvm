// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_invoke.rs

//
// 场景：panic 调用点是 invoke 时，终止调用必须插入在其前，原 invoke 改为
// unreachable，landingpad 块保留，且最终 IR 通过 `verify`。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = true
        mode = "exit"
        exit_code = 7
    "#;

    let (ir, logs) = common::run_opt("rust_remove_panic", "invoke.ll", "rp,verify", toml);

    assert!(logs.contains("阻断了 1 处 panic 调用"), "logs:\n{logs}");
    assert!(
        ir.contains("call void @exit(i32 7)"),
        "invoke 前应插入终止调用:\n{ir}"
    );
    assert!(
        !ir.contains("invoke void @_ZN4core9panicking9panic_fmt"),
        "原 invoke 应被改写:\n{ir}"
    );
    assert!(
        ir.contains("landingpad { ptr, i32 }"),
        "landingpad 块应保留:\n{ir}"
    );
}
