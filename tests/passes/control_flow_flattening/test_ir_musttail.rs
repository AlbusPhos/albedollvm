// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_musttail.rs

//
// 场景：入口新增栈槽不会阻止 musttail 尾调用（llc 会把栈帧在 jmp 前释放），
// 因此含 musttail 的函数可被平坦化，且必须保持 musttail 调用紧邻 ret。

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

    let (ir, _logs) = common::run_opt(
        "control_flow_flattening",
        "musttail.ll",
        "cff,verify",
        toml,
    );

    let region = ir
        .split_once("define i32 @musttail_fn(")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| panic!("IR 中找不到函数 musttail_fn:\n{ir}"));
    assert!(
        region.contains("cff.loopEntry"),
        "含 musttail 的函数应被平坦化:\n{region}"
    );
    assert!(
        region.contains("musttail call i32 @sink_tail(i32 %v)\n  ret i32 %r"),
        "musttail 与 ret 必须保持紧邻:\n{region}"
    );
}
