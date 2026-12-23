// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_no_import_strict_zero.rs

//! Linux 零导入能力验证（极限受限环境）。
//!
//! `-nostartfiles` + `demo_cargo_nostartfiles` 的自定义 `_start`，
//! 要求未定义动态符号为空，用于评估 shellcode /
//! 无运行时依赖场景。大型工程的运行期正确性见 `test_cargo_stress.rs`，
//! 动态符号差分见 `test_cargo_e2e.rs`（均基于公共压测样例）。

#![cfg(all(target_os = "linux", not(albedollvm_wsl2)))]

#[path = "../../common/mod.rs"]
mod common;

mod support;

use std::path::Path;

/// 解析桩要求宿主程序有动态链接环境
const KEEP_LIBC: &str =
    " -C link-arg=-Wl,--no-as-needed -C link-arg=-lc -C link-arg=-Wl,--as-needed";

/// 运行 demo 的运行期自检：解析桩 / mem builtins / ABI 转发有误会直接失败或崩溃
fn run_self_check(bin: &Path) {
    common::run_demo(bin, &[]);
}

#[test]
fn run() {
    let extra_rustflags = format!("{KEEP_LIBC} -C link-arg=-nostartfiles");
    let bin = common::build_demo_with(common::CargoBuildOptions {
        project_dir: common::cargo_demo_nostartfiles("resolve_declare"),
        package: "demo",
        profile: "release",
        suite_tag: "rd-no-import-strict",
        passes: "rd",
        custom_toml: Some(support::ZERO_IMPORT_TOML),
        target: None,
        extra_rustflags: &extra_rustflags,
        cargo_features: &[],
        no_default_features: false,
        force_build_std: true,
    });

    run_self_check(&bin);

    let imports = common::undefined_dynamic_symbols(&bin);
    assert!(
        imports.is_empty(),
        "严格零导入失败，仍存在未定义动态符号: {imports:?}"
    );

    // 确认不是链接失败留下的空壳：仍是可执行 ELF。
    let bytes = std::fs::read(&bin).expect("读取构建产物失败");
    assert_eq!(
        bytes.get(0..4),
        Some(b"\x7fELF".as_slice()),
        "构建产物不是 ELF"
    );

    println!("[OK] rd-no-import-strict: 未定义动态符号为空（严格零导入）");
}
