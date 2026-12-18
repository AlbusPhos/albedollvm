// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_max_replaced_insts.rs
//
// 场景：max_replaced_insts 限制单函数成功替换的候选指令数；规则级覆盖可调整上限。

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
    let capped = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 100
        inst_pct = 100
        min_bitwidth = 8
        max_replaced_insts = 1
    "#;
    let (ir, logs) = common::run_opt(
        "mixed_boolean_arithmetic",
        "budget.ll",
        "mba,verify",
        capped,
    );
    let budget = func_region(&ir, "budget");
    assert!(
        logs.contains("函数 budget 完成 MBA 指令替换: 1 条二元/比较运算"),
        "max_replaced_insts = 1 应只替换 1 条候选:\n{logs}"
    );
    assert!(
        budget.contains("mba.add."),
        "首条 add 应被 MBA 替换:\n{budget}"
    );
    assert!(
        !budget.contains("mba.xor.") && !budget.contains("mba.sub."),
        "达到上限后 xor/sub 候选不应继续替换:\n{budget}"
    );

    let overridden = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 0
        inst_pct = 100
        min_bitwidth = 8
        max_replaced_insts = 1

        [[target_func.rules]]
        func = "budget"
        passes = { mixed_boolean_arithmetic = { max_replaced_insts = 2 } }
    "#;
    let (ir_rule, logs_rule) = common::run_opt(
        "mixed_boolean_arithmetic",
        "budget.ll",
        "mba,verify",
        overridden,
    );
    let budget_rule = func_region(&ir_rule, "budget");
    assert!(
        logs_rule.contains("函数 budget 完成 MBA 指令替换: 2 条二元/比较运算"),
        "规则覆盖 max_replaced_insts = 2 应允许替换 2 条候选:\n{logs_rule}"
    );
    assert!(
        budget_rule.contains("mba.add.") && budget_rule.contains("mba.xor."),
        "前两条 add/xor 应被 MBA 替换:\n{budget_rule}"
    );
    assert!(
        !budget_rule.contains("mba.sub."),
        "预算仍应阻止第三条 sub 候选替换:\n{budget_rule}"
    );
}
