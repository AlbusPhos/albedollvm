// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_unreachable_block.rs

//
// 场景：含不可达块的函数不再整函数跳过；可达块正常编码，不可达块只做边界解码。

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

    let (ir, logs) = common::run_opt("affine_encoding", "unreachable_block.ll", "ae,verify", toml);

    assert!(logs.contains("完成仿射编码"), "可达块应被编码:\n{logs}");
    let (entry, dead) = ir
        .split_once("\ndead:")
        .unwrap_or_else(|| panic!("IR 中找不到 dead 块:\n{ir}"));
    assert!(entry.contains("ae."), "入口块应进入编码域:\n{entry}");
    assert!(
        dead.contains("%u = add i32 %v, 1") && dead.contains("%v = add i32 %x, 2"),
        "不可达块应保持原指令（仅边界解码）:\n{dead}"
    );
}
