// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_non_utf8_name.rs

//
// 场景：函数名含非 UTF-8 字节时不得因 lossy 名称回查失败而 panic/abort，
// 注入应通过保留的函数句柄正常完成。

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
        insert_count_max = 0
        insert_pct = 0
        asm_count = 1
        asm_garbage = 8
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "non_utf8.ll", "ad,verify", toml);

    assert!(
        logs.contains("已向 1 个函数注入 1 处 anti-disassembly 模板"),
        "非 UTF-8 符号名函数应正常注入:\n{logs}"
    );
    assert!(ir.contains("asm sideeffect"), "应内联反反汇编汇编:\n{ir}");
    assert!(!ir.contains("__ollvm_anti_"));
}
