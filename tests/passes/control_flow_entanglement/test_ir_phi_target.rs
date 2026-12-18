// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_phi_target.rs

//
// 场景：无条件 br 目标块含 PHI 时，克隆垃圾块作为新前驱必须补全 PHI incoming，
// 经 opt verify 校验后仍为合法 IR。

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
    "#;

    let (ir, _logs) = common::run_opt("control_flow_entanglement", "cfe.ll", "cfe,verify", toml);

    let switch_phi = func_region(&ir, "switch_phi");
    assert!(
        switch_phi.contains("phi i32"),
        "switch_phi 的 PHI 应保留:\n{switch_phi}"
    );
    assert!(
        switch_phi
            .lines()
            .any(|line| line.contains("phi i32") && line.contains("blk_")),
        "PHI incoming 应包含克隆垃圾块前驱:\n{switch_phi}"
    );

    let loopy = func_region(&ir, "loopy");
    assert!(
        loopy
            .lines()
            .any(|line| line.contains("phi i32") && line.contains("blk_")),
        "loop PHI incoming 应包含克隆垃圾块前驱:\n{loopy}"
    );
}
