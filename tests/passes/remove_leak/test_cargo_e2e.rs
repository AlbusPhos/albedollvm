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
    let bin_path = common::build_demo_atest("remove_leak", "rl", "rl", None);

    common::run_demo(&bin_path, &[]);

    let bin_bytes = fs::read(&bin_path).expect("read compiled binary");
    let bin_lossy = String::from_utf8_lossy(&bin_bytes);
    assert!(!bin_lossy.contains("sk-live-0123456789"));
    assert!(!bin_lossy.contains("/rustc/"));
    assert!(!bin_lossy.contains("src/main.rs"));
}
