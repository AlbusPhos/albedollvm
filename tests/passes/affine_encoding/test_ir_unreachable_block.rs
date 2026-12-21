// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_unreachable_block.rs

//
// 场景：不可达块中的非 PHI 指令不会被编码改写，但 RAUW 可能令其持有编码值，
// 含不可达块的函数应整函数跳过。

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

    let (ir, logs) = common::run_opt("affine_encoding", "unreachable_block.ll", "ae,verify", toml);

    assert!(
        logs.contains("不可达基本块"),
        "应输出不可达块跳过日志:\n{logs}"
    );
    assert!(!ir.contains("ae."), "含不可达块的函数不应被编码:\n{ir}");
    assert!(ir.contains("%r = add i32 %x, 1"));
}
