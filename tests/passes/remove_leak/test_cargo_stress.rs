// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_cargo_stress.rs

//
// 场景：压测——挂载 `rl` 编译并运行公共压测样例，全部检查项必须通过。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [remove_leak]
        enabled = true
        enable_builtins = true

        [[remove_leak.rules]]
        name = "InternalSecretKey"
        min_len = 24
        max_len = 256
        substrings = ["sk-live-", "sk-test-"]
        regex = '(sk-(?:live|test)-[0-9a-zA-Z]{16,64})'
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "rl",
        passes: "rl",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
