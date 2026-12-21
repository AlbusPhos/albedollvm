// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_landingpad_phi.rs

//
// 场景：首条指令为 PHI、次条为 landingpad 的 EH pad 块仍按 landingpad 块处理，
// 即使 real_block_pct = 100 也不能被选作假边真实目标；opt verify 通过。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define void @{name}(");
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
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 100
        twin_pct = 0
        real_block_pct = 100
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe_landingpad_phi.ll",
        "cfe,verify",
        toml,
    );
    assert!(logs.contains("共纠缠"), "应改写 invoke 边:\n{logs}");

    let func = func_region(&ir, "eh_phi");
    assert!(
        func.contains("to label %__llvm_cfe_blk"),
        "invoke 正常目标应经过 trampoline:\n{func}"
    );
    assert!(
        func.contains("unwind label %lp"),
        "invoke unwind 目标应保持不变:\n{func}"
    );
    assert!(
        !func
            .lines()
            .filter(|line| !line.contains("unwind label %lp"))
            .any(|line| line.contains("label %lp")),
        "带前导 PHI 的 landingpad 块不应成为分支/假边目标:\n{func}"
    );
}
