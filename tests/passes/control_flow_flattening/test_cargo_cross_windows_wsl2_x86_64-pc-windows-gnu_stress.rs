// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_stress.rs

//
// 场景：压测——仅把公共压测样例工程自身函数设为强制目标，挂载 `cff` 编译并
// 运行全部检查项，验证复杂控制流、并发、异步、FFI、SIMD、unwind 等语义不被破坏。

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

        [[target_func.rules]]
        path = ["stress_cargo"]
        passes = { control_flow_flattening = {} }
        exclude = false
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "cff-wsl2",
        target: Some(common::WINDOWS_GNU_TARGET),
        passes: "cff",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
