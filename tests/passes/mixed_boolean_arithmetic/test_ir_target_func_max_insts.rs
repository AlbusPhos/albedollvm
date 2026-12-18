// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_target_func_max_insts.rs
//
// 场景：target_func 规则可提高或降低 skip_total_insts，而不是始终使用全局上限。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i32 @{name}(");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

#[test]
fn run() {
    // 全局 0 会跳过所有非空函数；规则为 target_fn 放宽上限后应允许其被替换。
    let raise_rule = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 0
        skip_total_insts = 0
        inst_pct = 100

        [[target_func.rules]]
        func = "target_fn"
        passes = { mixed_boolean_arithmetic = { skip_total_insts = 20000 } }
    "#;
    let (ir_raise, _logs_raise) = common::run_opt(
        "mixed_boolean_arithmetic",
        "target.ll",
        "mba,verify",
        raise_rule,
    );
    assert!(
        func_region(&ir_raise, "target_fn").contains("mba.add."),
        "规则提高 skip_total_insts 后 target_fn 应被替换:\n{ir_raise}"
    );
    assert!(
        !func_region(&ir_raise, "abstain_fn").contains("mba."),
        "未命中规则且 other_pct = 0 的函数仍应跳过:\n{ir_raise}"
    );

    // 全局上限足够；规则为 target_fn 收紧为 0 后应跳过该函数，显式规则函数继续处理。
    let lower_rule = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 0
        skip_total_insts = 20000
        inst_pct = 100

        [[target_func.rules]]
        func = "target_fn"
        passes = { mixed_boolean_arithmetic = { skip_total_insts = 0 } }

        [[target_func.rules]]
        func = "excluded_fn"
        passes = { mixed_boolean_arithmetic = {} }
    "#;
    let (ir_lower, _logs_lower) = common::run_opt(
        "mixed_boolean_arithmetic",
        "target.ll",
        "mba,verify",
        lower_rule,
    );
    assert!(
        !func_region(&ir_lower, "target_fn").contains("mba."),
        "规则降低 skip_total_insts = 0 后 target_fn 应被跳过:\n{ir_lower}"
    );
    assert!(
        func_region(&ir_lower, "excluded_fn").contains("mba.add."),
        "显式规则函数应继续被替换:\n{ir_lower}"
    );
}
