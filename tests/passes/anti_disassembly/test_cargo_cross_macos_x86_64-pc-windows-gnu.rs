// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_cargo_cross_macos_x86_64-pc-windows-gnu.rs

#![cfg(target_os = "macos")]

#[path = "../../common/mod.rs"]
mod common;

use std::fs;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-pc-windows-gnu"
        allocator = "talc"

        [anti_disassembly]
        enabled = true
        other_pct = 0
        insert_count_max = 0
        insert_pct = 100
        asm_count = 1
        asm_garbage = 8

        [[target_func.rules]]
        path = ["atest"]
        passes = { anti_disassembly = {} }
        exclude = false
    "#;

    let bin_path = common::build_demo_atest_for_target(
        "anti_disassembly",
        "ad-cross-macos",
        "ad",
        Some(toml),
        Some(common::WINDOWS_GNU_TARGET),
    );
    common::run_demo(&bin_path, &[]);

    let bin_bytes = fs::read(&bin_path).expect("read compiled PE binary");
    assert!(
        bin_bytes.starts_with(b"MZ"),
        "交叉编译产物应为 PE 可执行文件: {:?}",
        bin_path
    );
}
