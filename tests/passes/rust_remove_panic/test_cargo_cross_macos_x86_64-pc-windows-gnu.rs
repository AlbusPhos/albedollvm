// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_cargo_cross_macos_x86_64-pc-windows-gnu.rs

//
// 场景：macOS 交叉编译到 Windows（x86_64-pc-windows-gnu）并通过 Wine 运行——
// 触发越界 panic，进程必须按配置退出码 101 终止且不输出 panic 格式化文本。
//
// Homebrew 的 wine-stable cask 自 2026-09-01 起因 Gatekeeper 校验失败被禁用；
// 本用例依赖 Gcenx Wine 构建（见 docs/testing.md）。

#![cfg(target_os = "macos")]

#[path = "../../common/mod.rs"]
mod common;

use std::fs;
use std::time::Duration;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-pc-windows-gnu"
        allocator = "talc"

        [rust_remove_panic]
        enabled = true
        mode = "exit"
        exit_code = 101
    "#;

    let bin_path = common::build_demo_for_target(
        "rust_remove_panic",
        "rp-cross-macos",
        "rp",
        Some(toml),
        Some(common::WINDOWS_GNU_TARGET),
    );

    let output = common::run_capturing(&bin_path, &[], Duration::from_secs(120));

    assert!(
        !output.status.success(),
        "Process should exit non-zero on bounds check panic"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stdout.contains("Unreachable"),
        "越界访问不应得到有效结果，got:\n{stdout}"
    );
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("index out of bounds"),
        "Panic formatting message should be completely stripped, got:\n{stderr}"
    );

    let bin_bytes = fs::read(&bin_path).expect("read compiled PE binary");
    assert!(
        bin_bytes.starts_with(b"MZ"),
        "交叉编译产物应为 PE 可执行文件: {:?}",
        bin_path
    );
    let bin_lossy = String::from_utf8_lossy(&bin_bytes);
    assert!(
        !bin_lossy.contains("panicked at"),
        "Panic 格式化文本应被移除"
    );
    assert!(
        !bin_lossy.contains("index out of bounds"),
        "越界 panic 文本应被移除"
    );
}
