// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_simd_gated.rs
//
// 场景：向量 nsw/nuw/disjoint 默认按 poison refinement 替换；关闭该开关后恢复跳过。
// 非 eq/ne 比较、浮点向量与 samesign 比较保持跳过；i8 向量与标量控制用例仍替换。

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
    let default_toml = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 100
        inst_pct = 100
        simd_enabled = true
    "#;

    let (ir, _logs) = common::run_opt(
        "mixed_boolean_arithmetic",
        "simd_gated.ll",
        "mba,verify",
        default_toml,
    );

    let refined = func_region(&ir, "refined_vec");
    assert!(
        refined.contains("mba.add.") && refined.contains("mba.sub.") && refined.contains("mba.or."),
        "默认 poison refinement 应替换带标志的向量算术:\n{refined}"
    );
    for unexpected in ["add nsw", "sub nuw", "or disjoint"] {
        assert!(
            !refined.contains(unexpected),
            "默认 poison refinement 应移除向量标志 ({unexpected}):\n{refined}"
        );
    }

    assert!(
        func_region(&ir, "narrow_vec").contains("mba.add."),
        "i8 向量加法应被替换:\n{ir}"
    );
    for name in ["samesign_vec", "non_eq_vec", "float_vec"] {
        let region = func_region(&ir, name);
        assert!(
            !region.contains("mba."),
            "门控向量函数 {name} 不应被替换:\n{region}"
        );
    }
    assert!(
        func_region(&ir, "scalar_ctrl").contains("mba.add."),
        "标量控制函数 scalar_ctrl 应被替换:\n{ir}"
    );

    let disabled_toml = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 100
        inst_pct = 100
        simd_enabled = true
        poison_refinement_enabled = false
    "#;
    let (ir_disabled, _logs_disabled) = common::run_opt(
        "mixed_boolean_arithmetic",
        "simd_gated.ll",
        "mba,verify",
        disabled_toml,
    );
    let refined_disabled = func_region(&ir_disabled, "refined_vec");
    for expected in [
        "add nsw <4 x i32>",
        "sub nuw <4 x i32>",
        "or disjoint <4 x i32>",
    ] {
        assert!(
            refined_disabled.contains(expected),
            "关闭 poison refinement 后向量标志指令应保持原样 ({expected}):\n{refined_disabled}"
        );
    }
    assert!(
        !refined_disabled.contains("mba."),
        "关闭 poison refinement 后 refined_vec 不应被替换:\n{refined_disabled}"
    );
    assert!(
        !func_region(&ir_disabled, "samesign_vec").contains("mba."),
        "samesign_vec 保持跳过:\n{ir_disabled}"
    );
    assert!(
        func_region(&ir_disabled, "scalar_ctrl").contains("mba.add."),
        "关闭 poison refinement 不应禁用无标志标量替换:\n{ir_disabled}"
    );
}
