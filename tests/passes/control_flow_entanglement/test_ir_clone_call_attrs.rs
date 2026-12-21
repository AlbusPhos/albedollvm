// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_clone_call_attrs.rs

//
// 场景：带非 C 调用约定 / swifterror 等 ABI 敏感属性的调用不得进入克隆池，
// 否则克隆调用会把实参替换为 scratch 全局量并产出 verifier 非法 IR。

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

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "clone_call_attrs.ll",
        "cfe,verify",
        toml,
    );

    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");
    assert_eq!(
        ir.matches("@callee_swift").count(),
        2,
        "swiftcc/swifterror 调用不得被克隆出新调用点:\n{ir}"
    );
    assert!(ir.contains("call swiftcc void @callee_swift(ptr swifterror %err)"));
}
