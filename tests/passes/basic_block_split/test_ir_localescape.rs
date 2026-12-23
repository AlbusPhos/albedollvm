// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_ir_localescape.rs

//
// 场景：入口块含入口专用 intrinsic `llvm.localescape` 时，入口块只在
// localescape 与静态 alloca 之后切分（这些指令必须留在入口块），同一函数的
// 普通块仍正常切分，全程 verify 通过。

#[path = "../../common/mod.rs"]
mod common;

/// 截取 `from` 标记到 `to` 标记（不含）之间的 IR 片段。
fn region<'a>(ir: &'a str, from: &str, to: &str) -> &'a str {
    let start = ir
        .find(from)
        .unwrap_or_else(|| panic!("IR 中找不到 {from}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest.find(to).unwrap_or(rest.len());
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
        skip_total_blocks = 512
    "#;

    let (ir, _logs) = common::run_opt("basic_block_split", "localescape.ll", "bbs,verify", toml);

    let entry = region(&ir, "entry:", "body:");
    assert!(
        !entry.contains("bbs.split"),
        "入口块不应在 localescape / 静态 alloca 之前切分:\n{entry}"
    );
    assert!(
        entry.contains("llvm.localescape"),
        "localescape 必须留在入口块:\n{entry}"
    );
    assert!(
        entry.contains("alloca i32"),
        "静态 alloca 必须留在入口块:\n{entry}"
    );

    let body = &ir[ir.find("body:").expect("应保留 body 块")..];
    assert!(
        body.contains("bbs.split"),
        "入口块之后的普通块应正常切分:\n{body}"
    );
}
