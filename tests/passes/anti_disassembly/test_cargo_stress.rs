// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_cargo_stress.rs

// 压测固定在 x86 系宿主按默认目标构建；AArch64 模板注入由 test_ir_aarch64 覆盖。
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [anti_disassembly]
        enabled = true
        other_pct = 50
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "ad",
        passes: "ad",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
