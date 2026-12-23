// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_disabled.rs

//
// 场景：配置禁用时输出跳过日志，panic 函数与调用点保持原样，
// 也不创建 exit / llvm.trap 声明。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = false
    "#;

    let (ir, logs) = common::run_opt("rust_remove_panic", "panic.ll", "rp,verify", toml);

    assert!(logs.contains("RustRemovePanic"), "logs:\n{logs}");
    assert!(logs.contains("Pass 已在配置中禁用，跳过。"));
    assert!(
        ir.contains("define void @_ZN4core9panicking18panic_bounds_check"),
        "panic 函数应保持原样:\n{ir}"
    );
    assert!(!ir.contains("@exit("), "禁用时不应创建 exit 声明:\n{ir}");
    assert!(
        !ir.contains("@llvm.trap"),
        "禁用时不应创建 llvm.trap 声明:\n{ir}"
    );
}
