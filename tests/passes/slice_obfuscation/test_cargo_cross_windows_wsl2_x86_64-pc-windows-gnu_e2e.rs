// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_e2e.rs

//
// 场景：WSL2 内交叉编译到 Windows（x86_64-pc-windows-gnu）并在真实 Windows 上运行（interop）——
// 命中规则的密钥必须从 PE 可执行文件中消失，且运行期解密结果正确。

#![cfg(all(target_os = "linux", target_arch = "x86_64", albedollvm_wsl2))]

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

        [slice_obfuscation]
        enabled = true
        other_pct = 0

        [[slice_obfuscation.rules]]
        name = "SoE2ESecret"
        min_len = 24
        max_len = 256
        substr = ["sk-live-so-e2e-"]
        regex = 'sk-live-so-e2e-[0-9a-f]{16}'
        level = 2
    "#;

    let bin_path = common::build_demo_for_target(
        "slice_obfuscation",
        "so-cross-wsl2",
        "so",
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
    let bin_lossy = String::from_utf8_lossy(&bin_bytes);
    assert!(
        !bin_lossy.contains("sk-live-so-e2e-0123456789abcdef"),
        "明文敏感字节串不应存在于编译后的 PE 可执行文件中"
    );
    assert!(
        !bin_lossy.contains("Bearer sk-live-so-e2e-"),
        "明文前缀与特征子串不应存在于编译后的 PE 可执行文件中"
    );
}
