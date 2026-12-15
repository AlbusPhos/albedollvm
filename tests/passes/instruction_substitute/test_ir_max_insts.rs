// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/instruction_substitute/test_ir_max_insts.rs

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [instruction_substitute]
        enabled = true
        other_pct = 100
        inst_pct = 100
        const_pct = 100
        max_total_insts = 1
    "#;

    let (ir, logs) = common::run_opt("instruction_substitute", "substitute.ll", "is,verify", toml);
    assert!(logs.contains("超过上限"), "logs:\n{logs}");
    assert!(
        !ir.contains("__is_noise_pool"),
        "超限函数不应创建噪音池:\n{ir}"
    );
    assert!(!ir.contains("is.add.xor"), "超限函数不应被替换:\n{ir}");
    assert!(ir.contains("@arith"), "原函数应保留:\n{ir}");
    assert!(
        ir.contains("declare i32 @sink(i32)"),
        "声明函数应保留:\n{ir}"
    );
}
