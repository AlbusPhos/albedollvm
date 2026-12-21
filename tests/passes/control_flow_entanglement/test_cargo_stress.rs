// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_cargo_stress.rs

//
// 场景：压测——挂载 `cfe` 编译并运行公共压测样例，全部检查项必须通过。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [control_flow_entanglement]
        enabled = true
        other_pct = 25


        [[target_func.rules]]
        path = ["stress_cargo"]
        passes = { control_flow_entanglement = {} }
        exclude = false
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "cfe",
        passes: "cfe",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
