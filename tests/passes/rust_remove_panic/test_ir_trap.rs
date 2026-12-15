// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_trap.rs

//
// 场景：trap 模式下 panic 函数被改写为 `llvm.trap`，保留 operand bundle，
// 且空壳函数被 GlobalDCE 清理。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = true
        mode = "trap"
    "#;

    let (ir, logs) = common::run_opt("rust_remove_panic", "panic.ll", "rp,verify", toml);

    assert!(logs.contains("发现 2 个 rust panic 相关函数 (mode: Trap)"));
    assert!(ir.contains("call void @llvm.trap()"));
    assert!(
        ir.contains(r#"[ "deopt"(i32"#),
        "Operand bundle must be preserved"
    );
    assert!(
        !ir.contains("define internal void @_ZN4core9panicking18panic_bounds_check"),
        "Gutted panic function should be removed by GlobalDCE"
    );
}
