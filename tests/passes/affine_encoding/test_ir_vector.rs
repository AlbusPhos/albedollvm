// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_vector.rs

//
// 场景：定长整数向量进入编码域：splat 常量、逐 lane 的 add/mul/trunc/select
// 与向量 icmp eq，verifier 通过。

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

    let (ir, logs) = common::run_opt("affine_encoding", "vector.ll", "ae,verify", toml);

    assert!(logs.contains("完成仿射编码"), "向量应被编码:\n{logs}");
    assert!(ir.contains("ae.addsub"), "向量加法应进入编码域:\n{ir}");
    assert!(ir.contains("ae.mulc"), "向量乘常量应进入编码域:\n{ir}");
    assert!(ir.contains("ae.not"), "向量取反应进入编码域:\n{ir}");
    assert!(
        ir.contains("select <4 x i1>"),
        "select 应保留向量条件:\n{ir}"
    );
}
