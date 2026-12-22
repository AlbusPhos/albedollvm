// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_e2e.rs

//
// 场景：WSL2 内交叉编译到 Windows（x86_64-pc-windows-gnu）并在真实 Windows 上运行（interop）——
// 递归/循环/match/多线程语义自检全部通过；PRNG helper 按 Windows 目标编译与链接。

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

        [control_flow_flattening]
        enabled = true
        other_pct = 0
        dispatch = "splitmix64"

        [[target_func.rules]]
        path = ["demo"]
        passes = { control_flow_flattening = {} }
        exclude = false
    "#;

    let bin_path = common::build_demo_for_target(
        "control_flow_flattening",
        "cff-cross-wsl2",
        "cff",
        Some(toml),
        Some(common::WINDOWS_GNU_TARGET),
    );
    common::run_demo(&bin_path, &[]);
}
