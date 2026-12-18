// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_post_opt.rs

//
// 场景：cff 之后继续执行 O2，fix_stack 降级栈槽应保持 volatile，不被
// mem2reg/SROA 提升为带 undef 入边的 SSA PHI，分发器保持存在且 verify 通过。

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
        "cff_post_opt.ll",
        "cff,default<O2>,verify",
        toml,
    );
    assert!(logs.contains("平坦化 branchy"), "logs:\n{logs}");
    assert!(ir.contains("cff.loopEntry"), "O2 后分发器仍应存在:\n{ir}");
    assert!(
        ir.contains("store volatile i32"),
        "降级栈槽访问应保持 volatile:\n{ir}"
    );
    assert!(
        !ir.contains("undef, %entry"),
        "降级栈槽不应被重新提升为带 undef 入边的 PHI:\n{ir}"
    );
}
