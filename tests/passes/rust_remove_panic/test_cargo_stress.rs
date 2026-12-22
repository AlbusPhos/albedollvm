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
// `rp` 在 exit 模式下把 panic 改写为直接 `exit(101)`，不经过 unwind；
// 依赖 `catch_unwind` 的 `panic-probes` 探测项按设计无法通过，因此关闭该 feature。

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
