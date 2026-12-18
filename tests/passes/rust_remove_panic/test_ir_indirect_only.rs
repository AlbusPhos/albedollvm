// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_indirect_only.rs

//
// 场景：panic 相关声明只被全局函数指针间接引用、没有直接调用点时，
// 不应有实际改写，也不应创建 exit / llvm.trap 声明或修改 IR。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = true
        mode = "trap"
    "#;

    let (ir, logs) = common::run_opt("rust_remove_panic", "indirect_only.ll", "rp,verify", toml);

    assert!(logs.contains("无需改写"), "应输出无需改写日志:\n{logs}");
    assert!(
        !ir.contains("@llvm.trap"),
        "无需改写时不应创建 llvm.trap 声明:\n{ir}"
    );
    assert!(
        !ir.contains("@exit("),
        "无需改写时不应创建 exit 声明:\n{ir}"
    );
    assert!(
        ir.contains("declare void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()"),
        "原声明应保持不变:\n{ir}"
    );
    assert!(
        ir.contains("@panic_ptr = global ptr @_ZN4core9panicking9panic_fmt17h1234567890abcdefE"),
        "函数指针引用应保持不变:\n{ir}"
    );
}
