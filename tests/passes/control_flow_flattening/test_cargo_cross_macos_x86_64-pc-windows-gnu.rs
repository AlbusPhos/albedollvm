// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_cargo_cross_macos_x86_64-pc-windows-gnu.rs

//
// 场景：macOS 交叉编译到 Windows（x86_64-pc-windows-gnu）并通过 Wine 运行——
// 递归/循环/match/多线程语义自检全部通过；PRNG helper 按 Windows 目标编译与链接。

#![cfg(target_os = "macos")]

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-pc-windows-gnu"
        allocator = "talc"

        [control_flow_flattening]
        enabled = true
        other_pct = 0
        splitmix64_weight = 0
        xoshiro_weight = 100
        cwg_weight = 0

        [[target_func.rules]]
        path = ["atest"]
        passes = { control_flow_flattening = {} }
        exclude = false
    "#;

    let bin_path = common::build_demo_atest_for_target(
        "control_flow_flattening",
        "cff-cross-macos",
        "cff",
        Some(toml),
        Some(common::WINDOWS_GNU_TARGET),
    );
    common::run_demo(&bin_path, &[]);
}
