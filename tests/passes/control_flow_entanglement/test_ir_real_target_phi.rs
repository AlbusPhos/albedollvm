// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_real_target_phi.rs

//
// 场景：real_block_pct = 100 时允许假边指向含 PHI 的真实块，并为 PHI 补 incoming；
// 目标块仅存一个含 PHI 的合法候选，最终不生成克隆假块且 verify 通过。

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
        other_pct = 0
        uncond_pct = 100
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        twin_pct = 0
        real_block_pct = 0

        [[target_func.rules]]
        func = "phi_real_target"
        passes = { control_flow_entanglement = {
            real_block_pct = 100,
        } }
    "#;

    let (ir, logs) = common::run_opt("control_flow_entanglement", "cfe.ll", "cfe,verify", toml);
    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");

    let region = func_region(&ir, "phi_real_target");
    assert!(
        !region.contains("blk_"),
        "全部命中真实块假边时不应生成克隆假块:\n{region}"
    );
    assert!(
        region.lines().any(|line| {
            line.contains("phi i32") && line.contains("undef") && line.contains("%real_next")
        }),
        "PHI 应补入来自真实块假边的 undef incoming:\n{region}"
    );
    assert!(
        region.matches("cfe.pred.cmp").count() >= 1,
        "应生成谓词守卫分支:\n{region}"
    );
}
