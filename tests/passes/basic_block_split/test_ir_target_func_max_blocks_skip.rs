// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_ir_target_func_max_blocks_skip.rs
//
// 场景：target_func 规则可覆盖 skip_total_blocks。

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
        other_pct = 100
        skip_total_blocks = 512

        [[target_func.rules]]
        func = "giant"
        passes = { basic_block_split = { skip_total_blocks = 1000 } }

        [[target_func.rules]]
        func = "normal"
        passes = { basic_block_split = { skip_total_blocks = 0 } }
    "#;

    let (ir, _logs) = common::run_opt(
        "basic_block_split",
        "bbs_many_blocks.ll",
        "bbs,verify",
        toml,
    );

    let giant = func_region(&ir, "giant");
    assert!(
        giant.contains("bbs.split"),
        "规则覆盖 skip_total_blocks = 1000 应允许 giant 切分:\n{giant}"
    );

    let normal = func_region(&ir, "normal");
    assert!(
        !normal.contains("bbs.split"),
        "规则覆盖 skip_total_blocks = 0 应跳过 normal:\n{normal}"
    );
}
