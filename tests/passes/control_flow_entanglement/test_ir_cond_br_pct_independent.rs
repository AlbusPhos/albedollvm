// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_cond_br_pct_independent.rs
//
// 场景：各类型概率独立抽样，cond_br_pct 可独立于 uncond_pct 生效。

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
        uncond_pct = 0
        cond_br_pct = 100
        switch_pct = 0
        invoke_pct = 0
        twin_pct = 0
    "#;

    let (ir, _logs) = common::run_opt("control_flow_entanglement", "cfe.ll", "cfe,verify", toml);

    let loopy = func_region(&ir, "loopy");
    assert!(
        loopy.contains("%cfe.pred = call i1 @"),
        "cond_br_pct = 100 应独立守卫条件分支:\n{loopy}"
    );

    let branch_chain = func_region(&ir, "branch_chain");
    assert!(
        !branch_chain.contains("cfe.pred") && !branch_chain.contains("blk_"),
        "uncond_pct = 0 时无条件边不应被改写:\n{branch_chain}"
    );
}
