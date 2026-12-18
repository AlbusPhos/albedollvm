// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_target_skip.rs

//
// 场景：target_func 显式排除某函数时，即便 other_pct = 100，该函数也不纠缠，
// 其余函数正常纠缠。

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
        uncond_pct = 100
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        twin_pct = 0
        real_block_pct = 0

        [[target_func.rules]]
        func = "switch_phi"
        passes = { control_flow_entanglement = {} }
        exclude = true
    "#;

    let (ir, _logs) = common::run_opt("control_flow_entanglement", "cfe.ll", "cfe,verify", toml);

    let switch_phi = func_region(&ir, "switch_phi");
    assert!(
        !switch_phi.contains("cfe.pred") && !switch_phi.contains("blk_"),
        "被 target_func 排除的函数不应纠缠:\n{switch_phi}"
    );

    let loopy = func_region(&ir, "loopy");
    assert!(
        loopy.contains("cfe.pred") && loopy.contains("blk_"),
        "未排除函数应正常纠缠:\n{loopy}"
    );
}
