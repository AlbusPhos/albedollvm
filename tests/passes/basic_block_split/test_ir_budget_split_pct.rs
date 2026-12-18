// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_ir_budget_split_pct.rs
//
// 场景：max_added_blocks 与 split_pct 预算控制切分刀数；刀数由凹曲线决定；
// split_pct = 0 不切分。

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
    // long_straight 有 13 条可切分指令：曲线目标为 2 刀，预算 2 时用满 2 刀。
    let full = r#"
        [basic_block_split]
        enabled = true
        other_pct = 100
        max_added_blocks = 2
        split_pct = 100
    "#;
    let (ir_full, logs_full) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", full);
    assert!(
        logs_full.contains("函数 long_straight 共切分 2 刀"),
        "最大预算应用满曲线目标 2 刀:\n{logs_full}"
    );
    assert!(
        func_region(&ir_full, "long_straight").contains("bbs.split"),
        "long_straight 应包含切分子块:\n{ir_full}"
    );

    // split_pct = 50 时目标预算为 ceil(2 * 50 / 100) = 1 刀。
    let half = r#"
        [basic_block_split]
        enabled = true
        other_pct = 100
        max_added_blocks = 2
        split_pct = 50
    "#;
    let (_ir_half, logs_half) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", half);
    assert!(
        logs_half.contains("函数 long_straight 共切分 1 刀"),
        "split_pct = 50 应把目标预算降为 1 刀:\n{logs_half}"
    );

    // split_pct = 0 等效于不切分。
    let zero = r#"
        [basic_block_split]
        enabled = true
        other_pct = 100
        max_added_blocks = 30
        split_pct = 0
    "#;
    let (ir_zero, _logs_zero) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", zero);
    assert!(
        !ir_zero.contains("bbs.split"),
        "split_pct = 0 不应产生任何切分:\n{ir_zero}"
    );
}
