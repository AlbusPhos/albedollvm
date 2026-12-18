// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_max_insts.rs

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [affine_encoding]
        enabled = true
        other_pct = 100
        encode_pct = 100
        skip_total_insts = 0
    "#;

    let (ir, logs) = common::run_opt(
        "affine_encoding",
        "affine.ll",
        "affine_encoding,verify",
        toml,
    );
    assert!(logs.contains("超过上限"), "logs:\n{logs}");
    assert!(!ir.contains("ae."), "超限函数不应被编码:\n{ir}");
    assert!(ir.contains("@arith"), "原函数应保留:\n{ir}");
    assert!(
        ir.contains("declare i32 @sink(i32)"),
        "声明函数应保留:\n{ir}"
    );
}
