// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_skip_total_blocks_zero.rs

//
// 场景：skip_total_blocks = 0 表示无上限，多块函数仍被平坦化（旧语义会跳过全部非空函数）。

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
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [control_flow_flattening]
        enabled = true
        other_pct = 100
        skip_total_blocks = 0
        dispatch = "splitmix64"
    "#;

    let (ir, logs) = common::run_opt("control_flow_flattening", "cff.ll", "cff,verify", toml);
    assert!(
        !logs.contains("超过平坦化上限"),
        "0 不应触发上限跳过:\n{logs}"
    );
    let loopy = func_region(&ir, "loopy");
    assert!(
        loopy.contains("cff.loopEntry"),
        "skip_total_blocks = 0 时应无上限平坦化:\n{loopy}"
    );
}
