// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_helper_partial.rs

//
// 场景：模块中只存在部分 CFF helper 定义时，应告警并跳过平坦化，
// 不得复用不完整符号集合或在未定义 helper 上插入调用。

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
        "cff_helper_partial.ll",
        "cff,verify",
        toml,
    );
    assert!(logs.contains("不完整"), "应输出 helper 不完整告警:\n{logs}");
    assert!(
        !ir.contains("cff.loopEntry"),
        "不完整 helper 集合时不应平坦化:\n{ir}"
    );
    assert!(
        !ir.contains("call i32 @_llvm_cff_splitmix64_peek"),
        "不应插入对已有 helper 的调用:\n{ir}"
    );
}
