// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_disabled.rs

//
// 场景：配置禁用时，IR 必须原样保留（不链接谓词桩、不新增任何块）。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [control_flow_entanglement]
        enabled = false
        other_pct = 100
    "#;

    let (ir, logs) = common::run_opt("control_flow_entanglement", "cfe.ll", "cfe,verify", toml);
    assert!(
        logs.contains("Pass 已在配置中禁用，跳过。"),
        "logs:\n{logs}"
    );
    assert!(!ir.contains("cfe.pred"), "禁用时不应有守卫桩:\n{ir}");
    assert!(
        !ir.contains("load atomic volatile i32"),
        "禁用时不应创建 ghost state 加载:\n{ir}"
    );
    assert!(!ir.contains("blk_"), "禁用时不应有假块:\n{ir}");
    assert!(
        !ir.lines().any(|line| line.contains("call i1 @")),
        "禁用时不应链接谓词桩:\n{ir}"
    );
    assert!(ir.contains("@branch_chain"), "原函数应保留:\n{ir}");
}
