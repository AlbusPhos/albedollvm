// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_cargo_e2e.rs

//
// 场景：效果验证——敏感字符串与源码路径必须从二进制中擦除。

#[path = "../../common/mod.rs"]
mod common;

use std::fs;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [remove_leak]
        enabled = true
        enable_builtins = true

        [[remove_leak.rules]]
        name = "InternalSecretKey"
        min_len = 24
        max_len = 256
        substrings = ["sk-live-", "sk-test-"]
        regex = '(sk-(?:live|test)-[0-9a-zA-Z]{16,64})'
    "#;

    let bin_path = common::build_demo("remove_leak", "rl", "rl", Some(toml));

    common::run_demo(&bin_path, &[]);

    let bin_bytes = fs::read(&bin_path).expect("read compiled binary");
    let bin_lossy = String::from_utf8_lossy(&bin_bytes);
    assert!(!bin_lossy.contains("sk-live-0123456789"));
    // 预编译 std 自身带有 /rustc/<hash>/library 路径字符串，插件只处理当前 crate 的
    // CGU（非 build-std 时 std 位码不经过插件）；这里验证 crate 自己嵌入的 RustcLibrary
    // 路径确实被内置规则擦除，而不是要求整个二进制不含 std 的这类字符串。
    assert!(
        !bin_lossy.contains("0123456789abcdef0123456789abcdef01234567"),
        "内置 RustcLibrary 规则应擦除 crate 内嵌的 /rustc 路径"
    );
    assert!(!bin_lossy.contains("src/main.rs"));
}
