// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_disabled.rs

//
// 场景：配置禁用时，常量数组必须保持明文。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [slice_obfuscation]
        enabled = false
        other_pct = 100
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "bytes.ll", "so,verify", toml);
    assert!(logs.contains("Pass 已在配置中禁用，跳过。"));
    assert!(ir.contains("sk-live-0123456789abcdef1234"));
    assert!(ir.contains("Bearer phi-branch-alpha!"));
}
