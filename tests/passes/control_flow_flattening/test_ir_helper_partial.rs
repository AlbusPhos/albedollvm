// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_helper_partial.rs

//
// 场景：模块中只存在部分 CFF helper 定义时，应告警并改用唯一 internal 名字
// 重新链接完整 helper 副本，不复用不完整符号集合。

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
    let f = ir
        .split_once("define i32 @f(")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| panic!("IR 中找不到函数 f:\n{ir}"));
    assert!(f.contains("cff.loopEntry"), "应使用新 helper 平坦化:\n{f}");
    assert!(
        !ir.contains("call i32 @_llvm_cff_splitmix64_peek(ptr"),
        "不应插入对已有不完整 helper 的调用:\n{ir}"
    );
}
