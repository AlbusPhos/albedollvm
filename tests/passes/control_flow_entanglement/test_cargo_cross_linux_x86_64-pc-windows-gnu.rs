// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_cargo_cross_linux_x86_64-pc-windows-gnu.rs

//
// 场景：Linux 交叉编译到 Windows（x86_64-pc-windows-gnu）并通过 Wine 运行——
// 直块/循环/match/递归的语义自检全部通过；不透明谓词桩按 Windows 目标编译。

#![cfg(all(target_os = "linux", not(albedollvm_wsl2)))]

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-pc-windows-gnu"
        allocator = "talc"

        [control_flow_entanglement]
        enabled = true
        other_pct = 0
        pred_level = "mixed"

        [[target_func.rules]]
        path = ["demo"]
        passes = { control_flow_entanglement = {} }
        exclude = false
    "#;

    let bin_path = common::build_demo_for_target(
        "control_flow_entanglement",
        "cfe-cross",
        "cfe",
        Some(toml),
        Some(common::WINDOWS_GNU_TARGET),
    );
    common::run_demo(&bin_path, &[]);
}
