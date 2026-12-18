// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_cargo_cross_macos_x86_64-pc-windows-gnu.rs

//
// 场景：macOS 交叉编译到 Windows（x86_64-pc-windows-gnu）并通过 Wine 运行——
// 直块/循环/match/递归的语义自检全部通过。
//
// Homebrew 的 wine-stable cask 自 2026-09-01 起因 Gatekeeper 校验失败被禁用；
// 本用例依赖 Gcenx Wine 构建（见 docs/testing.md）。

#![cfg(target_os = "macos")]

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-pc-windows-gnu"
        allocator = "talc"

        [basic_block_split]
        enabled = true
        other_pct = 0

        [[target_func.rules]]
        path = ["atest"]
        passes = { basic_block_split = {} }
        exclude = false
    "#;

    let bin_path = common::build_demo_atest_for_target(
        "basic_block_split",
        "bbs-cross-macos",
        "bbs",
        Some(toml),
        Some(common::WINDOWS_GNU_TARGET),
    );
    common::run_demo(&bin_path, &[]);
}
