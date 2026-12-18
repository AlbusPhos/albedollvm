// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_cond_br.rs

//
// 场景：cond_br_pct = 100 时，条件分支两个目标改为经过受守卫 trampoline，
// 目标块 PHI incoming 前驱同步替换为 trampoline，IR verify 通过。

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
        switch_pct = 0
        invoke_pct = 0
        real_block_pct = 0
        cond_br_pct = 100
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe_edges.ll",
        "cfe,verify",
        toml,
    );
    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");

    let cond_fn = func_region(&ir, "cond_fn");
    let branch_line = cond_fn
        .lines()
        .find(|line| line.trim_start().starts_with("br i1 %done,"))
        .unwrap_or_else(|| panic!("cond_fn 缺少条件分支:\n{cond_fn}"));
    let targets: Vec<&str> = branch_line
        .split("label %")
        .skip(1)
        .map(|target| target.trim().trim_end_matches(','))
        .collect();
    assert_eq!(targets.len(), 2, "条件分支应有两个目标:\n{branch_line}");
    assert!(
        targets[0].starts_with("__llvm_cfe_blk") && targets[1].starts_with("__llvm_cfe_blk"),
        "条件分支两个目标应改为 trampoline:\n{branch_line}"
    );
    assert!(
        cond_fn.contains("%cfe.pred = call i1 @"),
        "cond_fn 应存在守卫调用:\n{cond_fn}"
    );

    let cond_phi = func_region(&ir, "cond_phi");
    assert!(
        cond_phi
            .lines()
            .any(|line| line.contains("phi i32") && line.contains("[ %i, %__llvm_cfe_blk")),
        "merge PHI incoming 前驱应更新为 trampoline 并保留 incoming 值:\n{cond_phi}"
    );
    assert!(
        cond_phi.contains("%cfe.pred = call i1 @"),
        "cond_phi 应存在守卫调用:\n{cond_phi}"
    );
}
