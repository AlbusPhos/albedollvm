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
// 类型错误的调用，必须告警并跳过平坦化。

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
        logs.contains("签名不匹配"),
        "应输出 helper 签名不匹配告警:\n{logs}"
    );
    assert!(
        !ir.contains("cff.loopEntry"),
        "签名不匹配时不得平坦化:\n{ir}"
    );
    assert!(ir.contains("define i64 @_llvm_cff_splitmix64_peek()"));
}
