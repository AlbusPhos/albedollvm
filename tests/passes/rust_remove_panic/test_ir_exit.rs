// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_exit.rs

//
// 场景：exit 模式下 panic 函数被改写为带自定义退出码的 `exit` 调用。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = true
        mode = "exit"
        exit_code = 233
    "#;

    let (ir, logs) = common::run_opt("rust_remove_panic", "panic.ll", "rp,verify", toml);

    assert!(logs.contains("发现 2 个 rust panic 相关函数 (mode: Exit)"));
    assert!(ir.contains("call void @exit(i32 233)"));
}
