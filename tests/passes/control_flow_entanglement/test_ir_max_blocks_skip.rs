// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_max_blocks_skip.rs

//
// 场景：块数超过 skip_total_blocks 的函数整函数跳过（loopy 有 3 块，
// 上限设 2）；块数不超限的 two_block 正常纠缠；`0` 表示无上限，loopy 照常纠缠。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i32 @{name}(");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [control_flow_entanglement]
        enabled = true
        other_pct = 100
        skip_total_blocks = 2
        uncond_pct = 100
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        twin_pct = 0
        real_block_pct = 0
    "#;

    let (ir, _logs) = common::run_opt("control_flow_entanglement", "cfe.ll", "cfe,verify", toml);

    let loopy = func_region(&ir, "loopy");
    assert!(
        !loopy.contains("cfe.pred") && !loopy.contains("blk_"),
        "块数超限的函数应整函数跳过:\n{loopy}"
    );

    let two_block = func_region(&ir, "two_block");
    assert!(
        two_block.contains("cfe.pred") && two_block.contains("blk_"),
        "块数不超限的函数应正常纠缠:\n{two_block}"
    );

    let unlimited_toml = toml.replace("skip_total_blocks = 2", "skip_total_blocks = 0");
    let (ir, _logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe.ll",
        "cfe,verify",
        &unlimited_toml,
    );
    let loopy = func_region(&ir, "loopy");
    assert!(
        loopy.contains("cfe.pred"),
        "skip_total_blocks = 0 表示无上限，loopy 应正常纠缠:\n{loopy}"
    );
}
