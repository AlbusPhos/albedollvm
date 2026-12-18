// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_ir_target_func_budget_split_pct.rs
//
// 场景：target_func 规则可覆盖 max_added_blocks 与 split_pct；空规则表显式选中并继承全局配置。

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
    let toml = r#"
        [basic_block_split]
        enabled = true
        other_pct = 0

        [[target_func.rules]]
        func = "loopy"
        passes = { basic_block_split = { split_pct = 0 } }

        [[target_func.rules]]
        func = "long_straight"
        passes = { basic_block_split = { max_added_blocks = 1, split_pct = 100 } }

        [[target_func.rules]]
        func = "switch_phi"
        passes = { basic_block_split = {} }
    "#;

    let (ir, logs) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", toml);

    let loopy = func_region(&ir, "loopy");
    assert!(
        !loopy.contains("bbs.split"),
        "规则覆盖 split_pct = 0 应阻止 loopy 切分:\n{loopy}"
    );

    let long_straight = func_region(&ir, "long_straight");
    assert!(
        long_straight.contains("bbs.split"),
        "规则覆盖 max_added_blocks = 1 应切分 long_straight:\n{long_straight}"
    );
    assert!(
        logs.contains("函数 long_straight 共切分 1 刀"),
        "规则覆盖 max_added_blocks = 1 应限制为 1 刀:\n{logs}"
    );

    let switch_phi = func_region(&ir, "switch_phi");
    assert!(
        switch_phi.contains("bbs.split"),
        "空规则表应显式选中并继承全局配置切分 switch_phi:\n{switch_phi}"
    );

    let comdat_fn = func_region(&ir, "comdat_fn");
    assert!(
        !comdat_fn.contains("bbs.split"),
        "全局 other_pct = 0 时未命中规则的函数应跳过:\n{comdat_fn}"
    );
}
