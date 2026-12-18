// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_rewrite_budget.rs
//
// 场景：max_replaced_insts 只统计非 icmp eq/ne 指令；中间的 icmp 改写不应占用预算。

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
    let toml = r#"
        [affine_encoding]
        enabled = true
        other_pct = 100
        skip_total_insts = 20000
        max_replaced_insts = 2
        min_bitwidth = 8
        encode_pct = 100
        rekey_pct = 100
    "#;

    let (ir, logs) = common::run_opt("affine_encoding", "budget.ll", "ae,verify", toml);
    let budget = func_region(&ir, "budget");
    assert!(
        budget.matches("ae.addsub.sum").count() >= 2,
        "两条 add 都应在 max_replaced_insts = 2 预算内被编码:\n{budget}\nlogs:\n{logs}"
    );
    assert!(
        logs.contains("完成仿射编码: 3 条指令进入编码域"),
        "总改写统计应包含 2 条 add + 1 条 icmp:\n{logs}"
    );
}
