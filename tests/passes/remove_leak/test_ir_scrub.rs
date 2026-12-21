// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_ir_scrub.rs

//
// 场景：启用内置规则与自定义规则时，敏感字符串、源码路径必须从 IR 中擦除。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [remove_leak]
        enabled = true
        enable_builtins = true

        [[remove_leak.rules]]
        name = "InternalSecretKey"
        min_len = 16
        max_len = 256
        substrings = ["sk-live-", "sk-test-"]
        regex = '(sk-(?:live|test)-[0-9a-zA-Z]{16,64})'
    "#;

    let (ir, logs) = common::run_opt("remove_leak", "leak.ll", "rl,verify", toml);

    assert!(logs.contains("已清理 3 个敏感字符串常量。"));
    // 调试日志不得回显被擦除的敏感原文。
    assert!(logs.contains("Found [InternalSecretKey] match at offset"));
    assert!(!logs.contains("sk-live-0123456789abcdef"));
    assert!(!logs.contains("/rustc/3659db0d3e2cd634c766fcda79ed118eca31a3fd"));
    assert!(!logs.contains("src/utils/helper.rs"));
    assert!(!ir.contains("/rustc/3659db0d3e2cd634c766fcda79ed118eca31a3fd"));
    assert!(!ir.contains("src/utils/helper.rs"));
    assert!(!ir.contains("sk-live-0123456789abcdef"));

    assert!(ir.contains("@rustc_path = private unnamed_addr constant [74 x i8]"));
    assert!(ir.contains("@src_path = private unnamed_addr constant [19 x i8]"));
    assert!(
        ir.contains(r#"@safe_str = private unnamed_addr constant [12 x i8] c"hello world\00""#)
    );
}
