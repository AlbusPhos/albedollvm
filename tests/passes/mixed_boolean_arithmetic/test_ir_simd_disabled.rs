// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_simd_disabled.rs
//
// 场景：simd_enabled = false 时只跳过向量；规则级 simd_enabled = true 可重新启用向量。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("@{name}(");
    let at = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let start = ir[..at].rfind("\ndefine ").map_or(0, |i| i + 1);
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

#[test]
fn run() {
    let disabled = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 100
        inst_pct = 100
        min_bitwidth = 8
        simd_enabled = false
    "#;
    let (ir, _logs) = common::run_opt(
        "mixed_boolean_arithmetic",
        "simd.ll",
        "mba,verify",
        disabled,
    );

    for name in ["simd_ops", "simd_const", "scalable_ops"] {
        let region = func_region(&ir, name);
        assert!(
            !region.contains("mba."),
            "simd_enabled = false 时向量函数 {name} 不应被替换:\n{region}"
        );
    }
    assert!(
        func_region(&ir, "scalar_mixed").contains("mba.add."),
        "simd_enabled = false 不应禁用标量替换:\n{ir}"
    );

    let rule_override = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 0
        inst_pct = 100
        min_bitwidth = 8
        simd_enabled = false

        [[target_func.rules]]
        func = "simd_ops"
        passes = { mixed_boolean_arithmetic = { simd_enabled = true } }

        [[target_func.rules]]
        func = "scalar_mixed"
        passes = { mixed_boolean_arithmetic = {} }
    "#;
    let (ir_rule, _logs_rule) = common::run_opt(
        "mixed_boolean_arithmetic",
        "simd.ll",
        "mba,verify",
        rule_override,
    );
    assert!(
        func_region(&ir_rule, "simd_ops").contains("mba.add."),
        "规则级 simd_enabled = true 应启用 simd_ops 的向量替换:\n{ir_rule}"
    );
    assert!(
        !func_region(&ir_rule, "scalable_ops").contains("mba."),
        "未命中规则的可扩展向量函数应保持跳过:\n{ir_rule}"
    );
}
