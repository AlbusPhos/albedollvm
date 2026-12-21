// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_cargo_stress.rs

//
// 场景：压测——挂载 `so` 编译并运行公共压测样例，全部检查项必须通过。
//
// 用 `module` 规则把样例自身的全部常量数组（8 ~ 128 位宽）都纳入 level 2 混淆。
// 不使用 `other_pct = 100` 全量抽样：它同样作用于全部依赖，常量表较大的 crate
// （如 `gimli`）单次 IR 合成就需要数分钟和数 GB 内存。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [slice_obfuscation]
        enabled = true
        other_pct = 0

        [[slice_obfuscation.rules]]
        name = "StressSampleConstArrays"
        module = "stress_cargo"
        level = 2
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "so",
        passes: "so",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
