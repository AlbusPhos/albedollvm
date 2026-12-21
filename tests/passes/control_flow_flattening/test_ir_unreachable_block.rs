// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_unreachable_block.rs

//
// 场景：不可达块内的 SSA 使用在 LLVM 合法但不满足常规支配关系；平坦化后这些块
// 变为可达会触发 verifier 错误，因此含不可达块的函数必须整函数跳过。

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
        "unreachable_block.ll",
        "cff,verify",
        toml,
    );

    assert!(
        logs.contains("不可达基本块"),
        "应输出不可达块跳过日志:\n{logs}"
    );
    assert!(
        !ir.contains("cff.loopEntry"),
        "含不可达块的函数不应被平坦化:\n{ir}"
    );
    assert!(ir.contains("%u = add i32 %v, 1"));
    assert!(!ir.contains("_llvm_cff_"));
}
