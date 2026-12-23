// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_ir_target_func_max_blocks_skip.rs
//
// 场景：target_func 规则可覆盖 skip_total_blocks：有限阈值整函数跳过，
// `0` 表示无上限、照常切分。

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
        func = "loopy"
        passes = { basic_block_split = { skip_total_blocks = 2 } }

        [[target_func.rules]]
        func = "long_straight"
        passes = { basic_block_split = { skip_total_blocks = 0 } }
    "#;

    let (ir, logs) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", toml);

    let loopy = func_region(&ir, "loopy");
    assert!(
        !loopy.contains("bbs.split"),
        "规则覆盖 skip_total_blocks = 2 应跳过 3 块的 loopy:\n{loopy}"
    );
    assert!(
        logs.contains("块数") && logs.contains("超过上限 2"),
        "应输出块数上限跳过日志:\n{logs}"
    );

    let long_straight = func_region(&ir, "long_straight");
    assert!(
        long_straight.contains("bbs.split"),
        "规则覆盖 skip_total_blocks = 0 表示无上限，应切分:\n{long_straight}"
    );
}
