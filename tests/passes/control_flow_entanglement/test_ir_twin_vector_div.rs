// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_twin_vector_div.rs

//
// 场景：twin 运行期路径会真实执行克隆的向量整数除法/取模，操作数合成必须
// 遵守 NonZeroDivisor（向量逐 lane splat），不得生成零除数导致 UB/poison。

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
        twin_pct = 100
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "twin_vector_div.ll",
        "cfe,verify",
        toml,
    );

    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");
    assert!(
        !ir.lines().any(|line| {
            (line.contains("udiv <4 x i32>") || line.contains("urem <4 x i32>"))
                && line.contains("zeroinitializer")
        }),
        "向量除法/取模的克隆操作数不得为零除数:\n{ir}"
    );
    assert!(ir.contains("cfe.twop"), "应生成 twin 克隆指令:\n{ir}");
}
