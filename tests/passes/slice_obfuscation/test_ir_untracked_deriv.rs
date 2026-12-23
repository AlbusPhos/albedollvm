// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_untracked_deriv.rs

//
// 场景：insertvalue 会把指针装进聚合，后续对齐假设跟不住。必须放弃整段常量，
// 而不是先替换再留下未降级的访问。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [slice_obfuscation]
        enabled = true
        stack_budget = 0
        other_pct = 100
        other_level = 2
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "untracked_deriv.ll", "so,verify", toml);

    assert!(
        logs.contains("无法跟踪指针派生链"),
        "未知派生应放弃该常量，日志：\n{logs}"
    );
    assert!(
        ir.contains("sk-live-0123456"),
        "跟不住时明文必须保留：\n{ir}"
    );
    assert!(
        ir.contains("insertvalue { ptr } poison, ptr @arr, 0"),
        "未知派生的原指令必须保持不变：\n{ir}"
    );
}
