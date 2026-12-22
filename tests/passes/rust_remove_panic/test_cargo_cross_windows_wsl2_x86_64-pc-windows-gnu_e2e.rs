// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_e2e.rs

//
// 场景：WSL2 内交叉编译到 Windows（x86_64-pc-windows-gnu）并在真实 Windows 上运行（interop）——
// 触发越界 panic，进程必须按配置退出码 101 终止且不输出 panic 格式化文本。

#![cfg(all(target_os = "linux", target_arch = "x86_64", albedollvm_wsl2))]

#[path = "../../common/mod.rs"]
mod common;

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
        "rp-cross-wsl2",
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
}
