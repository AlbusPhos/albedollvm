// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_target_func_min_bitwidth.rs
//
// 场景：target_func 规则可提高或降低 min_bitwidth，实际候选位宽门控使用规则解析后的配置。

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
    // 全局要求 64 位；规则把 arith 降到 8 位后，i32 函数应被替换。
    let lower_width = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 0
        inst_pct = 100
        min_bitwidth = 64

        [[target_func.rules]]
        func = "arith"
        passes = { mixed_boolean_arithmetic = { min_bitwidth = 8 } }
    "#;
    let (ir_lower, _logs_lower) = common::run_opt(
        "mixed_boolean_arithmetic",
        "substitute.ll",
        "mba,verify",
        lower_width,
    );
    assert!(
        func_region(&ir_lower, "arith").contains("mba."),
        "规则降低 min_bitwidth = 8 后 arith 应被替换:\n{ir_lower}"
    );

    // 全局要求 8 位；规则把 arith 提高到 64 位后，i32 函数应跳过，而显式包含的 i64 函数继续替换。
    let raise_width = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 0
        inst_pct = 100
        min_bitwidth = 8

        [[target_func.rules]]
        func = "arith"
        passes = { mixed_boolean_arithmetic = { min_bitwidth = 64 } }

        [[target_func.rules]]
        func = "const_user"
        passes = { mixed_boolean_arithmetic = {} }
    "#;
    let (ir_raise, _logs_raise) = common::run_opt(
        "mixed_boolean_arithmetic",
        "substitute.ll",
        "mba,verify",
        raise_width,
    );
    assert!(
        !func_region(&ir_raise, "arith").contains("mba."),
        "规则提高 min_bitwidth = 64 后 i32 函数 arith 应跳过:\n{ir_raise}"
    );
    assert!(
        func_region(&ir_raise, "const_user").contains("mba."),
        "i64 函数 const_user 应继续被替换:\n{ir_raise}"
    );
}
