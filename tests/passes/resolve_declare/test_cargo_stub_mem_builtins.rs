// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_cargo_stub_mem_builtins.rs

//
// 场景：解析桩 mem/str 依赖在本地化后不得残留为未定义动态符号。
//
// 直接转发工具链 `compiler_builtins::mem` 实现，不依赖
// `-Z build-std-features`。

#![cfg(all(unix, not(albedollvm_wsl2)))]

#[path = "../../common/mod.rs"]
mod common;

use std::collections::BTreeSet;

const RD_E2E_TOML_MEM_BUILTINS: &str = r#"
    [rust_toolchain]
    toolchain = "__TEST_TOOLCHAIN__"
    allocator = "talc"

    [resolve_declare]
    enabled = true
    other_level = 0
    other_pct = 100
    stub_mem_builtins = true
"#;

#[test]
fn run() {
    let rd_bin = common::build_stress_sample(common::StressOptions {
        suite_tag: "rd-stubmem",
        passes: "rd",
        custom_toml: Some(RD_E2E_TOML_MEM_BUILTINS),
        // mem/str 符号本地化需覆盖 std CGU 的调用，强制 build-std。
        force_build_std: true,
        ..Default::default()
    });

    common::run_stress_sample(&rd_bin);

    let rd: BTreeSet<String> = common::undefined_dynamic_symbols(&rd_bin);
    for sym in ["bcmp", "memcpy", "memmove", "memset", "memcmp", "strlen"] {
        assert!(
            !rd.contains(sym),
            "解析桩 mem/str 依赖仍残留为未定义动态符号: {sym}，全部符号: {rd:?}"
        );
    }
    assert!(
        rd.contains("pow"),
        "未启用 resolve_math_intrinsics 时 pow 应保持 libm 导入: {rd:?}"
    );
    println!(
        "[OK] rd-stubmem: 解析桩 mem/str 导入已本地化，剩余动态符号 {} 个",
        rd.len()
    );
}
