// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_cargo_e2e.rs

//
// 场景：真实 Cargo 工程在 cff 下编译并运行，循环、多臂 match、递归与多线程
// 并发调用的语义自检全部通过。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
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

    let bin_path = common::build_demo_atest("control_flow_flattening", "cff", "cff", Some(toml));
    common::run_demo(&bin_path, &[]);
}
