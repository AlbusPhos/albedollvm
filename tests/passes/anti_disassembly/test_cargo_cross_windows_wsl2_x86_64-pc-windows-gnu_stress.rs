// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_stress.rs

#![cfg(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64"))]
#![cfg(all(target_os = "linux", target_arch = "x86_64", albedollvm_wsl2))]

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-pc-windows-gnu"

        [anti_disassembly]
        enabled = true
        other_pct = 50
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "ad-wsl2",
        target: Some(common::WINDOWS_GNU_TARGET),
        passes: "ad",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
