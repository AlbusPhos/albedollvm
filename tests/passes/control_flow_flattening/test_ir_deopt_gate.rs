// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_deopt_gate.rs

//
// 场景：含 `llvm.experimental.deoptimize` 调用的函数必须跳过平坦化，
// 避免 fix_stack 降级其返回值破坏 deopt 调用与返回值约束。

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
        dispatch = "xoshiro"
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_flattening",
        "deopt_gate.ll",
        "cff,verify",
        toml,
    );

    assert!(
        logs.contains("去优化敏感 intrinsic llvm.experimental.deoptimize"),
        "应输出去优化 intrinsic 跳过日志:\n{logs}"
    );
    assert!(
        !ir.contains("cff.loopEntry"),
        "含 deoptimize 的函数不应被平坦化:\n{ir}"
    );
    assert!(ir.contains("llvm.experimental.deoptimize"));
}
