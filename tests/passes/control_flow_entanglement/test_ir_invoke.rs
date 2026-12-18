// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_invoke.rs

//
// 场景：invoke_pct = 100 时，invoke 正常目标改为经过受守卫 trampoline，
// unwind 目标与 landingpad 保持原样，IR verify 通过。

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
        switch_pct = 0
        real_block_pct = 0
        invoke_pct = 100
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe_edges.ll",
        "cfe,verify",
        toml,
    );
    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");

    let invoke_fn = func_region(&ir, "invoke_fn");
    assert!(
        invoke_fn.contains("invoke i32 @sink(i32 %x)"),
        "invoke_fn 缺少 invoke:\n{invoke_fn}"
    );
    assert!(
        invoke_fn.contains("to label %__llvm_cfe_blk"),
        "invoke 正常目标应改为 trampoline:\n{invoke_fn}"
    );
    assert!(
        invoke_fn.contains("unwind label %lp"),
        "invoke unwind 目标应保持不变:\n{invoke_fn}"
    );
    assert!(
        invoke_fn.contains("landingpad"),
        "landingpad 应保持不变:\n{invoke_fn}"
    );
    assert!(
        invoke_fn.contains("%cfe.pred = call i1 @"),
        "invoke_fn 应存在守卫调用:\n{invoke_fn}"
    );
}
