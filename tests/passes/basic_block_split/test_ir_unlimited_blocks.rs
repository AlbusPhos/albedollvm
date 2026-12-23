// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_ir_unlimited_blocks.rs

//
// 场景：`skip_total_blocks = 0` 表示不设块数上限，多块函数（loopy 共 3 块）
// 仍会被切分，而不是被当作“超过 0 上限”整函数跳过。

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
        max_added_blocks = 30
        skip_total_blocks = 0
    "#;

    let (ir, logs) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", toml);

    assert!(
        !logs.contains("超过上限"),
        "skip_total_blocks = 0 不应产生块数上限跳过日志:\n{logs}"
    );
    let loopy = func_region(&ir, "loopy");
    assert!(
        loopy.contains("bbs.split"),
        "多块函数在无上限时仍应被切分:\n{loopy}"
    );
}
