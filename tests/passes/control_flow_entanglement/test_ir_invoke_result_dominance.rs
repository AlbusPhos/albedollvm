// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_invoke_result_dominance.rs

//
// 场景：unwind 清理路径上的无条件边改写时，真实块假边目标校验必须遵守 invoke
// 正常边可用性；不得跳到使用 invoke 结果却未经正常边的块，opt verify 通过。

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
        real_block_pct = 100
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe_invoke_result_dominance.ll",
        "cfe,verify",
        toml,
    );
    assert!(
        logs.contains("共纠缠"),
        "应改写 unwind 路径上的无条件边:\n{logs}"
    );

    let func = func_region(&ir, "invoke_dom");
    assert!(
        func.contains("%cfe.pred = call i1 @"),
        "cleanup 块应生成守卫调用:\n{func}"
    );
    assert!(
        !func
            .lines()
            .any(|line| line.trim_start().starts_with("br ") && line.contains("label %normal")),
        "invoke 结果使用块不应成为 unwind 路径守卫的假边目标:\n{func}"
    );
}
