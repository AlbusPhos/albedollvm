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
// 直块/循环/match/递归的语义自检全部通过；不透明谓词桩按 Windows 目标编译。
//
// Homebrew 的 wine-stable cask 自 2026-09-01 起因 Gatekeeper 校验失败被禁用；
// 本用例依赖 Gcenx Wine 构建（见 docs/testing.md）。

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

        [basic_block_split]
        enabled = true
        other_pct = 0
        mandatory_blocks = 0
        pred_level = "mixed"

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

    let bin_bytes = fs::read(&bin_path).expect("read compiled PE binary");
    assert!(
        bin_bytes.starts_with(b"MZ"),
        "交叉编译产物应为 PE 可执行文件: {:?}",
        bin_path
    );
    // ghost_state 是 Pass 实际完成切分后才创建的模块级全局量。
    let bin_lossy = String::from_utf8_lossy(&bin_bytes);
    assert!(
        bin_lossy.contains("__llvm_ghost_state"),
        "PE 中缺少 ghost_state，BasicBlockSplit 可能未实际生效"
    );
}
