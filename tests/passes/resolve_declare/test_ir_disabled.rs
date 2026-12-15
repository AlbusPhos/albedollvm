// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_ir_disabled.rs

//
// 场景：配置禁用时，所有外部声明必须保持原样。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [resolve_declare]
        enabled = false
    "#;

    let (ir, logs) = common::run_opt("resolve_declare", "resolve.ll", "rd,verify", toml);
    assert!(logs.contains("ResolveDeclare"), "logs:\n{logs}");
    assert!(logs.contains("Pass 已在配置中禁用，跳过。"));
    assert!(ir.contains("declare ptr @malloc("));
    assert!(ir.contains("@environ = external global ptr"));
}
