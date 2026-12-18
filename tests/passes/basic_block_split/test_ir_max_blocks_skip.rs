// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_ir_max_blocks_skip.rs
//
// 场景：可配置块数安全阈值 skip_total_blocks 生效：giant 共 513 个基本块，
// 阈值 512 下整函数跳过；块数不超限的 normal 正常切分。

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
        split_pct = 100
        skip_total_blocks = 512
    "#;

    let (ir, _logs) = common::run_opt(
        "basic_block_split",
        "bbs_many_blocks.ll",
        "bbs,verify",
        toml,
    );

    let giant = func_region(&ir, "giant");
    assert!(
        !giant.contains("bbs.split"),
        "块数超过 skip_total_blocks = 512 的函数应整函数跳过:\n{giant}"
    );

    let normal = func_region(&ir, "normal");
    assert!(
        normal.contains("bbs.split"),
        "块数不超限的函数应正常切分:\n{normal}"
    );
}
