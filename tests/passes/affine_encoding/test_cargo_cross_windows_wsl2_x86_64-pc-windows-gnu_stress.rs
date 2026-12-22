// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_stress.rs

#![cfg(all(target_os = "linux", target_arch = "x86_64", albedollvm_wsl2))]

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-pc-windows-gnu"
        allocator = "talc"

        [affine_encoding]
        enabled = true
        other_pct = 0
        skip_total_insts = 20000
        max_replaced_insts = 512
        min_bitwidth = 8
        encode_pct = 100
        rekey_pct = 50

        [[target_func.rules]]
        path = ["stress_cargo"]
        passes = { affine_encoding = {} }
        exclude = false
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "ae-wsl2",
        target: Some(common::WINDOWS_GNU_TARGET),
        passes: "ae",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
