// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_unreachable_returns_twice.rs

//
// 场景：先删除不可达块，再因 returns_twice 调用点跳过。删除必须留在输出中，
// 且不得平坦化。skip_total_blocks = 0 排除块数上限这条跳过路径。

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
        skip_total_blocks = 0
        dispatch = "splitmix64"
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_flattening",
        "unreachable_returns_twice.ll",
        "cff,verify",
        toml,
    );

    assert!(logs.contains("删除"), "应先删除不可达块:\n{logs}");
    assert!(
        logs.contains("returns_twice 调用点"),
        "应因 returns_twice 调用点跳过:\n{logs}"
    );
    assert!(!ir.contains("dead:"), "不可达块应已删除:\n{ir}");
    assert!(
        !ir.contains("cff.loopEntry"),
        "returns_twice 调用点不得平坦化:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @setjmp_like"),
        "可达调用点应保留:\n{ir}"
    );
}
