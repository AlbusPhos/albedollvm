// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_eh_cleanup_open.rs

//
// 场景：约 24 块的未闭环 Itanium cleanup 仍整函数跳过，日志含“未闭环”，
// 且不生成 cff.loopEntry。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [control_flow_flattening]
        enabled = true
        other_pct = 100
        dispatch = "splitmix64"
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_flattening",
        "eh_cleanup_open.ll",
        "cff,verify",
        toml,
    );

    assert!(
        logs.contains("未闭环"),
        "应输出 EH cleanup 未闭环跳过日志:\n{logs}"
    );
    assert!(
        !logs.contains("超过 cleanup 分析上限"),
        "24 块不应触发 cleanup 分析上限:\n{logs}"
    );
    assert!(
        !ir.contains("cff.loopEntry"),
        "未闭环 cleanup 不得平坦化:\n{ir}"
    );
    assert!(ir.contains("landingpad"), "landingpad 应保留:\n{ir}");
}
