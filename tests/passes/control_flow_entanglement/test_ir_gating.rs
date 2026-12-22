// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_gating.rs
//
// 场景：所有边类型概率为 0 时不做任何改写且不链接谓词桩。

#[path = "../../common/mod.rs"]
mod common;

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
        twin_pct = 0
    "#;

    let (ir, logs) = common::run_opt("control_flow_entanglement", "cfe.ll", "cfe,verify", toml);
    assert!(logs.contains("没有可纠缠"), "logs:\n{logs}");
    assert!(
        !ir.lines().any(|line| line.contains("call i1 @")),
        "不应链接谓词桩:\n{ir}"
    );
    assert!(
        !ir.contains("load atomic volatile i32"),
        "不应创建 ghost state 加载:\n{ir}"
    );
    assert!(!ir.contains("blk_"), "不应生成假块:\n{ir}");
}
