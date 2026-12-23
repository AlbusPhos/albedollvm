// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_cargo_e2e_trap.rs

//
// 场景：`mode = "trap"` 时触发数组越界 panic，进程必须以陷阱指令终止
// （Unix 下为信号），且不输出 panic 格式化文本。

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
        mode = "trap"
    "#;

    let bin_path = common::build_demo("rust_remove_panic", "rp-trap", "rp", Some(toml));

    let output = common::run_capturing(&bin_path, &[], Duration::from_secs(120));

    assert!(
        !output.status.success(),
        "trap 模式必须以非零状态终止，status: {:?}",
        output.status
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("index out of bounds"),
        "Panic formatting message should be completely stripped, got:\n{stderr}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert!(
            output.status.signal().is_some(),
            "llvm.trap 应由信号终止，status: {:?}",
            output.status
        );
    }
}
