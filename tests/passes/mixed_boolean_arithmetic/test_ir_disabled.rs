// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_disabled.rs

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [mixed_boolean_arithmetic]
        enabled = false
        other_pct = 100
        inst_pct = 100
    "#;

    let (ir, logs) = common::run_opt(
        "mixed_boolean_arithmetic",
        "substitute.ll",
        "mixed_boolean_arithmetic,verify",
        toml,
    );
    assert!(logs.contains("MixedBooleanArithmetic"), "logs:\n{logs}");
    assert!(
        logs.contains("Pass 已在配置中禁用，跳过。"),
        "logs:\n{logs}"
    );
    assert!(
        !ir.contains("__is_noise_pool"),
        "禁用时不应创建噪音池:\n{ir}"
    );
    assert!(!ir.contains("mba."), "禁用时不应替换指令:\n{ir}");
    assert!(ir.contains("@arith"), "原函数应保留:\n{ir}");
}
