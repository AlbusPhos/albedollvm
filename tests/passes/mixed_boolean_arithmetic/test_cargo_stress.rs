// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_cargo_stress.rs

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 0

        [[target_func.rules]]
        path = ["stress_cargo"]
        passes = { mixed_boolean_arithmetic = {} }
        exclude = false
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "mba",
        passes: "mba",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
