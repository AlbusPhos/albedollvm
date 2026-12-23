// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_phi_encode.rs

//
// 场景：PHI 结果本身进入编码域；入边（含循环背边与常量）统一重编码到 PHI 密钥，
// 边界使用者按需解码，verifier 通过。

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

    let (ir, logs) = common::run_opt("affine_encoding", "phi_encode.ll", "ae,verify", toml);

    assert!(logs.contains("完成仿射编码"), "PHI 场景应被编码:\n{logs}");
    assert!(
        ir.contains("ae.rekey"),
        "循环/汇合 PHI 的入边应发生重编码:\n{ir}"
    );
    assert!(
        !ir.contains("phi i32 [ %next, %loop ]"),
        "背边入边不应保留明文 %next:\n{ir}"
    );
    assert!(ir.contains("ae.dec"), "边界使用者应解码 PHI 结果:\n{ir}");
}
