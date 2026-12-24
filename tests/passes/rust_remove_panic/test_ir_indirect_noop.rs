// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_indirect_noop.rs

//
// 场景：`redirect_indirect = true` 时仅有聚合常量 / ConstantExpr 引用且直接调用点位于
// naked 函数时，没有可改写引用，不得创建终止桩或修改 IR。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = true
        mode = "trap"
        redirect_indirect = true
    "#;

    let (ir, _logs) = common::run_opt("rust_remove_panic", "indirect_noop.ll", "rp,verify", toml);

    assert!(
        !ir.contains("albedollvm.panic_stub"),
        "无可重定向引用时不应创建终止桩:\n{ir}"
    );
    assert!(
        !ir.contains("@llvm.trap"),
        "无可重定向引用时不应创建 llvm.trap 声明:\n{ir}"
    );
    assert!(
        !ir.contains("@exit("),
        "无可重定向引用时不应创建 exit 声明:\n{ir}"
    );
    assert!(
        ir.contains("@panic_table = global [1 x ptr] [ptr @_ZN4core9panicking9panic_fmt17h1234567890abcdefE]"),
        "聚合常量引用应保持不变:\n{ir}"
    );
    assert!(
        ir.contains("@panic_int = global i64 ptrtoint (ptr @_ZN4core9panicking9panic_fmt17h1234567890abcdefE to i64)"),
        "ConstantExpr 引用应保持不变:\n{ir}"
    );
    assert!(
        ir.contains("declare void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()"),
        "panic 声明应保持不变:\n{ir}"
    );
}
