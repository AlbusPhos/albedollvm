// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_helper_signature_mismatch.rs

//
// 场景：模块已存在同名 CFF helper 定义但签名不匹配时，不得直接复用并生成
// 类型错误的调用；改用唯一 internal 名字重新链接，只让该族失效而不放弃整个模块。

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
        "helper_signature_mismatch.ll",
        "cff,verify",
        toml,
    );

    assert!(
        logs.contains("ABI 不匹配") && logs.contains("改用唯一 internal 副本"),
        "应输出 helper 不可用告警:\n{logs}"
    );
    let f = ir
        .split_once("define i32 @f(")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| panic!("IR 中找不到函数 f:\n{ir}"));
    assert!(f.contains("cff.loopEntry"), "应使用新 helper 平坦化:\n{f}");
    assert!(ir.contains("define i64 @_llvm_cff_splitmix64_peek()"));
    assert!(
        !ir.contains("call i32 @_llvm_cff_splitmix64_peek(ptr"),
        "不得调用 ABI 不匹配的旧 helper:\n{ir}"
    );
}
