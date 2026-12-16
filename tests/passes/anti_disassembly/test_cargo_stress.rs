// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_cargo_stress.rs

// 压测按宿主默认目标构建；非 x86 宿主会全程跳过注入，仅在 x86 系宿主运行。
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [anti_disassembly]
        enabled = true
        other_pct = 0
        insert_count_max = 0
        insert_pct = 100
        asm_count = 1
        asm_garbage = 4

        [[target_func.rules]]
        path = ["poj_cargo"]
        passes = { anti_disassembly = {} }
        exclude = false
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "ad",
        passes: "ad",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
