// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_no_import_allow_crt.rs

//! Linux 零导入能力验证（现实可接受模式）。
//!
//! 允许 Pass 真正触及不到的 CRT / 链接器符号
//! （`__libc_start_main` / `__cxa_finalize` / `__gmon_start__` / `_ITM_*`），
//! 其余导入必须全部被消除。
//!
//! 该用例在 `resolve_declare` 自己的最小 demo（纯 Rust + Tokio）上验证，
//! 因此「除 CRT 外的导入全部消除」才能严格成立；真实大型工程的运行期正确性见
//! `test_cargo_stress.rs`，动态符号差分见 `test_cargo_e2e.rs`（均基于公共压测样例）。

#![cfg(all(target_os = "linux", not(albedollvm_wsl2)))]

#[path = "../../common/mod.rs"]
mod common;

mod support;

use std::path::Path;

/// CRT / 链接器生成、LLVM Pass 无法触及的符号。
fn is_crt_symbol(name: &str) -> bool {
    name == "__libc_start_main"
        || name == "__cxa_finalize"
        || name == "__gmon_start__"
        || name.starts_with("_ITM_")
}

/// 运行 demo 的运行期自检：解析桩 / mem builtins / ABI 转发有误会直接失败或崩溃
fn run_self_check(bin: &Path) {
    common::run_demo(bin, &[]);
}

#[test]
fn run() {
    let bin = common::build_demo_with(common::CargoBuildOptions {
        project_dir: common::cargo_demo("resolve_declare"),
        package: "demo",
        profile: "release",
        suite_tag: "rd-no-import-allow-crt",
        passes: "rd",
        custom_toml: Some(support::ZERO_IMPORT_TOML),
        target: None,
        extra_rustflags: "",
        cargo_features: &[],
        no_default_features: false,
        force_build_std: true,
    });

    run_self_check(&bin);

    let imports = common::undefined_dynamic_symbols(&bin);

    // Pass 能够触及的符号必须全部消失。
    for sym in [
        "bcmp",
        "strlen",
        "memcpy",
        "memmove",
        "memset",
        "memcmp",
        "pow",
        "__cxa_thread_atexit_impl",
    ] {
        assert!(
            !imports.contains(sym),
            "Pass 应能消除 {sym}，但仍残留: {imports:?}"
        );
    }

    // 只允许 CRT / 链接器生成、Pass 真正触及不到的符号。
    let unexpected: Vec<&String> = imports
        .iter()
        .filter(|sym| !is_crt_symbol(sym.as_str()))
        .collect();
    assert!(
        unexpected.is_empty(),
        "出现 Pass 未覆盖的非 CRT 导入: {unexpected:?}，全部: {imports:?}"
    );

    println!(
        "[OK] rd-no-import-allow-crt: 剩余导入 {} 个（均为 CRT）: {:?}",
        imports.len(),
        imports
    );
}
