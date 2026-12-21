// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_ir_localescape.rs

//
// 场景：入口块含入口专用 intrinsic `llvm.localescape` 时，切分入口块会把该调用
// 移入子块导致 verify 失败，因此整函数必须跳过。

#[path = "../../common/mod.rs"]
mod common;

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

    let (ir, logs) = common::run_opt("basic_block_split", "localescape.ll", "bbs,verify", toml);

    assert!(
        logs.contains("入口块专用 intrinsic llvm.localescape"),
        "应输出 localescape 跳过日志:\n{logs}"
    );
    assert!(
        !ir.contains("bbs.split"),
        "含 localescape 的函数不应被切分:\n{ir}"
    );
    assert!(ir.contains("call void (...) @llvm.localescape(ptr %slot)"));
}
