// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_ir_invalid_override.rs

//
// 场景：同名自定义规则校验失败（空 regex）时，内置规则必须保留并继续生效。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [remove_leak]
        enabled = true
        enable_builtins = true

        [[remove_leak.rules]]
        name = "SrcPath"
        regex = ""
    "#;

    let (ir, logs) = common::run_opt("remove_leak", "invalid_override.ll", "rl,verify", toml);

    assert!(logs.contains("规则 'SrcPath' 的 regex 为空，已跳过。"));
    assert!(
        logs.contains("已清理 1 个敏感字符串常量。"),
        "内置 SrcPath 规则应继续生效，日志：\n{logs}"
    );
    assert!(!ir.contains("src/abc.rs"));
}
