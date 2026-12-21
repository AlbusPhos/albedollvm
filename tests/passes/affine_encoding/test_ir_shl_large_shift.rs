// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_shl_large_shift.rs

//
// 场景：i64 移位量常量超过 32 位（如 2^32）不得被截断为合法移位量并错误改写为乘法。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [affine_encoding]
        enabled = true
        other_pct = 100
        skip_total_insts = 20000
        max_replaced_insts = 4096
        min_bitwidth = 8
        encode_pct = 100
        rekey_pct = 100
    "#;

    let (ir, logs) = common::run_opt("affine_encoding", "shl_large_shift.ll", "ae,verify", toml);

    assert!(logs.contains("AffineEncoding"), "logs:\n{logs}");
    assert!(
        ir.contains("shl i64 %x, 4294967296"),
        "越界移位量不得被截断改写:\n{ir}"
    );
    assert!(!ir.contains("ae."), "该函数不应生成仿射编码指令:\n{ir}");
}
