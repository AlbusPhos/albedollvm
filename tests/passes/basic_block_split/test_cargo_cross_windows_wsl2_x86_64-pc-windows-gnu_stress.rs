// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_stress.rs

//
// 场景：压测——挂载 `bbs` 编译并运行公共压测样例，全部检查项必须通过。
//
// 只用 target_func 规则把样例自身工程的函数设为强制目标，other_pct 归零：
// 依赖 crate 全量 Abstain 且不参与抽样，避免全依赖切分把构建时间打爆。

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

        [basic_block_split]
        enabled = true
        other_pct = 0

        [[target_func.rules]]
        path = ["stress_cargo"]
        passes = { basic_block_split = {} }
        exclude = false
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "bbs-wsl2",
        target: Some(common::WINDOWS_GNU_TARGET),
        passes: "bbs",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
