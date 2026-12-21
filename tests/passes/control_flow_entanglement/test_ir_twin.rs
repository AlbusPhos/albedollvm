// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_twin.rs

//
// 场景：twin_pct = 100 时，无条件边改写为运行期可选的语义双胞胎分支，
// 不链接不透明谓词桩；twin 块包含纯计算与 volatile 状态更新，目标块 PHI
// incoming 为 twin 前驱复制原值；全程 verify 通过。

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
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        twin_pct = 100
    "#;

    let (ir, logs) = common::run_opt("control_flow_entanglement", "cfe.ll", "cfe,verify", toml);
    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");
    assert!(
        !ir.lines().any(|line| line.contains("call i1 @")),
        "纯语义双胞胎模式不应链接不透明谓词调用:\n{ir}"
    );

    let branch_chain = func_region(&ir, "branch_chain");
    assert!(
        branch_chain.contains("cfe.tw.cmp"),
        "无条件边应改写为运行期双胞胎条件分支:\n{branch_chain}"
    );
    assert!(
        branch_chain.contains("_tw"),
        "应生成语义双胞胎块:\n{branch_chain}"
    );
    assert!(
        branch_chain.contains("load atomic volatile i32"),
        "双胞胎分支应依赖运行期 volatile 状态:\n{branch_chain}"
    );

    let loop_phi = func_region(&ir, "loopy");
    assert!(
        loop_phi
            .lines()
            .any(|line| line.contains("phi i32") && line.contains("blk_")),
        "目标块 PHI 应为 twin 前驱复制原 incoming:\n{loop_phi}"
    );
}
