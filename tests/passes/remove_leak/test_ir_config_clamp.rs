// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_ir_config_clamp.rs

//
// 场景：某字段越界（u8 写 256、负值等）不得导致整份配置反序列化失败并回退默认，
// 从而重新启用显式禁用的 Pass；越界值应饱和截断并由 finalize 归一。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [remove_leak]
        enabled = false

        [basic_block_split]
        other_pct = 256
        max_added_blocks = -7
    "#;

    let (ir, logs) = common::run_opt("remove_leak", "leak.ll", "rl,verify", toml);

    assert!(
        logs.contains("Pass 已在配置中禁用，跳过。"),
        "remove_leak 应保持禁用（不得因配置解析失败回退默认重新启用）:\n{logs}"
    );
    assert!(
        !logs.contains("解析失败"),
        "越界数值不应触发表级解析失败:\n{logs}"
    );
    assert!(ir.contains("sk-live-0123456789abcdef"));
}
