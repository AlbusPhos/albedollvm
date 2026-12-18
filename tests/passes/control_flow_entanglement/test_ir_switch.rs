// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_switch.rs

//
// 场景：switch_pct = 100 时，switch 各目标经过 trampoline 改写，
// 目标块 PHI incoming 前驱同步更新，IR verify 通过。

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
        twin_pct = 0
        cond_br_pct = 0
        invoke_pct = 0
        real_block_pct = 0
        switch_pct = 100
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe_edges.ll",
        "cfe,verify",
        toml,
    );
    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");

    let switch_fn = func_region(&ir, "switch_fn");
    let mut switch_lines = switch_fn
        .lines()
        .skip_while(|line| !line.contains("switch i32 %x"));
    let switch_line = switch_lines
        .next()
        .unwrap_or_else(|| panic!("switch_fn 缺少 switch:\n{switch_fn}"));
    assert!(
        switch_line.contains("label %__llvm_cfe_blk"),
        "switch default 目标应改为 trampoline:\n{switch_line}"
    );
    let case_lines: Vec<&str> = switch_lines
        .take_while(|line| !line.trim_start().starts_with(']'))
        .filter(|line| line.trim_start().starts_with("i32 ") && line.contains("label %"))
        .collect();
    assert!(
        !case_lines.is_empty(),
        "switch_fn 应保留 case:\n{switch_fn}"
    );
    assert!(
        case_lines
            .iter()
            .all(|line| line.contains("label %__llvm_cfe_blk")),
        "switch 所有唯一 case 目标应改为 trampoline:\n{case_lines:?}"
    );
    assert!(
        switch_fn.contains("%cfe.pred = call i1 @"),
        "switch_fn 应存在守卫调用:\n{switch_fn}"
    );

    let switch_phi = func_region(&ir, "switch_phi_target");
    let phi_line = switch_phi
        .lines()
        .find(|line| line.contains("phi i32") && line.contains("%x"))
        .unwrap_or_else(|| panic!("switch_phi_target 缺少 PHI:\n{switch_phi}"));
    assert!(
        phi_line.contains("blk_"),
        "switch 目标块 PHI incoming 前驱应更新为 trampoline:\n{phi_line}\n{switch_phi}"
    );
}
