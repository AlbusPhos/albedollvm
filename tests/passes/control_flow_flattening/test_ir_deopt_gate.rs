// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_deopt_gate.rs

//
// 场景：`llvm.experimental.deoptimize` 的返回值只被紧邻 ret 使用（verifier 也要求如此）
// 时精确豁免，可正常平坦化。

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
        !logs.contains("去优化敏感 intrinsic llvm.experimental.deoptimize"),
        "精确豁免时不应输出去优化 intrinsic 跳过日志:\n{logs}"
    );
    let with_deopt = ir
        .split_once("define i32 @with_deopt(")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| panic!("IR 中找不到函数 with_deopt:\n{ir}"));
    assert!(
        with_deopt.contains("cff.loopEntry"),
        "返回值只喂给紧邻 ret 的 deopt 函数应被平坦化:\n{with_deopt}"
    );
    assert!(ir.contains("llvm.experimental.deoptimize"));
}
