// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_ir_disabled.rs

//
// 场景：配置禁用时，Pass 必须跳过且不改写任何常量。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [remove_leak]
        enabled = false
    "#;

    let (ir, logs) = common::run_opt("remove_leak", "leak.ll", "rl,verify", toml);

    assert!(logs.contains("Pass 已在配置中禁用，跳过。"));
    assert!(ir.contains("sk-live-0123456789abcdef"));
}
