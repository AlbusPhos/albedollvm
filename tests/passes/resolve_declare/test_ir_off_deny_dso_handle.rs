// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_ir_off_deny_dso_handle.rs

//
// 场景：whitelist = "off" 关闭白名单闸门，但 deny-exact / deny-prefixes
// 优先于 off，__dso_handle 必须命中永久拒绝名单并保持原声明。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [resolve_declare]
        enabled = true
        whitelist = "off"
        other_pct = 100
    "#;

    let (ir, logs) = common::run_opt(
        "resolve_declare",
        "off_deny_dso_handle.ll",
        "rd,verify",
        toml,
    );

    assert!(
        logs.contains("符号 __dso_handle 命中永久拒绝名单"),
        "off 模式下 __dso_handle 应先被永久拒绝名单拦截:\n{logs}"
    );
    assert!(
        ir.contains("@__dso_handle = external global ptr"),
        "off 模式下 __dso_handle 必须保持原声明:\n{ir}"
    );
    assert!(
        !ir.contains("define internal"),
        "拒绝名单不得改写成解析桩:\n{ir}"
    );
}
