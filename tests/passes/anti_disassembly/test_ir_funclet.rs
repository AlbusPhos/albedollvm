// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_funclet.rs
//
// 场景：WinEH funclet 内的普通基本块（不含 token 指令）允许注入，且插入的调用
// 必须自动携带 "funclet" operand bundle，否则 IR 非法。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-unknown-linux-gnu"

        [anti_disassembly]
        enabled = true
        other_pct = 100
        insert_count_max = 2
        insert_pct = 100
        asm_count = 1
        asm_garbage = 8
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "anti_funclet.ll", "ad,verify", toml);

    assert!(
        logs.contains("已向 1 个函数注入 3 处 anti-disassembly 模板"),
        "入口、funclet 内普通块与 ok 块各应注入 1 处:\n{logs}"
    );
    assert!(
        ir.contains("catchpad within"),
        "catchpad 必须保留:\n{ir}"
    );

    let func_start = ir.find("define void @funclet_fn").expect("应保留目标函数");
    let func = &ir[func_start..];
    let middle_start = func.find("middle:").expect("应保留 middle 块");
    let middle = &func[middle_start..];
    let middle_end = middle.find("body:").unwrap_or(middle.len());
    assert!(
        middle[..middle_end].contains("asm sideeffect"),
        "funclet 内普通块应在带 funclet bundle 的调用内联后出现汇编:\n{middle}"
    );
}
