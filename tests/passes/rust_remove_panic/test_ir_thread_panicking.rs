// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_thread_panicking.rs

//
// 场景：`std::thread::panicking` 返回 i1，叶子是 `panicking`，不得被清空或改写。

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
        "thread_panicking.ll",
        "rp,verify",
        toml,
    );

    assert!(
        ir.contains("define i1 @_ZN3std6thread9panicking17h1234567890abcdefE()"),
        "panicking 函数体不得被清空:\n{ir}"
    );
    assert!(
        ir.contains("ret i1 false"),
        "panicking 实现应保持原样:\n{ir}"
    );
    assert!(
        ir.contains("call i1 @_ZN3std6thread9panicking17h1234567890abcdefE()"),
        "panicking 调用点不得被改写:\n{ir}"
    );
    assert!(!ir.contains("@exit("), "不得改写成 exit:\n{ir}");
    assert!(!ir.contains("@llvm.trap"), "不得改写成 trap:\n{ir}");
    assert!(
        !logs.contains("阻断了"),
        "不应改写 panicking:\n{logs}"
    );
}
