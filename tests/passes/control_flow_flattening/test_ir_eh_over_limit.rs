// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_eh_over_limit.rs

//
// 场景：520 块的未闭环 cleanup 超过支配分析上限。不能把算不出来当成没有 cleanup
// 后继续平坦化；必须在改写前跳过，输出不得出现 cff.loopEntry。
// skip_total_blocks = 0 确认跳过原因不是全局块数安全阀。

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
        "eh_over_limit.ll",
        "cff,verify",
        toml,
    );

    assert!(
        logs.contains("超过 cleanup 分析上限"),
        "应因 cleanup 分析上限跳过:\n{logs}"
    );
    assert!(
        !ir.contains("cff.loopEntry"),
        "超过分析上限的 EH 函数不得生成调度器"
    );
    assert!(ir.contains("landingpad"), "跳过前不得改写 landingpad");
}
