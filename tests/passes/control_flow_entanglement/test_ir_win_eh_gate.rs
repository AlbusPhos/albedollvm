// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_win_eh_gate.rs

//
// 场景：含 WinEH funclet（cleanuppad 及带 token 的 funclet 调用）的函数，
// CFE 必须整函数跳过，避免注入不带 "funclet" bundle 的谓词调用或跨 funclet 假边。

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
        uncond_pct = 100
        twin_pct = 0
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        real_block_pct = 0
    "#;

    let (ir, logs) = common::run_opt("control_flow_entanglement", "win_eh.ll", "cfe,verify", toml);

    assert!(
        logs.contains("WinEH funclet/token"),
        "应输出 WinEH funclet 跳过日志:\n{logs}"
    );
    assert!(
        !ir.contains("cfe.ghost_state") && !ir.contains("cfe.pred"),
        "含 funclet 的函数不应被注入任何 CFE 访问:\n{ir}"
    );
    assert!(ir.contains("cleanuppad within none"));
    assert!(ir.contains("cleanupret from %tok unwind to caller"));
}
