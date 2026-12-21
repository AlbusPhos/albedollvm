// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_cargo_stress.rs

//
// 场景：压测——挂载 `rp` 编译并运行公共压测样例，全部检查项必须通过。
//
// `rp` 会把 panic 改写为 trap，依赖 `catch_unwind` 的探测项按设计无法通过，
// 因此用 `--no-default-features` 关闭样例的 `panic-probes` feature。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [rust_remove_panic]
        enabled = true
        mode = "exit"
        exit_code = 101
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "rp",
        passes: "rp",
        custom_toml: Some(toml),
        no_default_features: true,
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
