// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_cargo_e2e.rs

//
// 场景：效果验证——触发数组越界 panic，进程必须按配置退出码 42 终止且不输出
// panic 格式化文本。

#[path = "../../common/mod.rs"]
mod common;

use std::time::Duration;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [rust_remove_panic]
        enabled = true
        mode = "exit"
        exit_code = 42
    "#;

    let bin_path = common::build_demo("rust_remove_panic", "rp", "rp", Some(toml));

    let output = common::run_capturing(&bin_path, &[], Duration::from_secs(120));

    assert_eq!(
        output.status.code(),
        Some(42),
        "越界 panic 必须按配置退出码终止，status: {:?}",
        output.status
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
