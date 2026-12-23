// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_i128.rs

//
// 场景：i128 标量进入编码域（MAX_AFFINE_BIT_WIDTH = 128），
// 宽常量读取不截断，i128 -> i64 的 trunc 派生低位兼容密钥。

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
        encode_pct = 100
        rekey_pct = 100
    "#;

    let (ir, logs) = common::run_opt("affine_encoding", "i128.ll", "ae,verify", toml);

    assert!(logs.contains("完成仿射编码"), "i128 应被编码:\n{logs}");
    assert!(ir.contains("ae.addsub"), "i128 加法应进入编码域:\n{ir}");
    assert!(ir.contains("ae.mulc"), "i128 乘常量应进入编码域:\n{ir}");
    assert!(
        ir.contains("123456789012345678901234567890") || ir.contains("ae.dec"),
        "宽常量应被正确读取并编码/解码:\n{ir}"
    );
}
