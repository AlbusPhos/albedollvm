// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rs2ir/build.rs

//! cargo / rustc 命令构造与统一的环境变量清洗。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::project::IrProject;
use crate::utils::conf::rust_toolchain::{Allocator, RustToolchainConfig};

/// 临时 IR 工程的实际编译 target。
pub(super) fn effective_target(tc_cfg: &RustToolchainConfig) -> Option<String> {
    if let Ok(value) = std::env::var("OLLVM_TEST_TARGET") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    tc_cfg.target().map(ToOwned::to_owned)
}

fn has_rlib(dir: &Path, prefix: &str) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        name.starts_with(prefix) && name.ends_with(".rlib")
    })
}

/// 目标工具链标准库组件是否已安装；未安装时改走 `-Z build-std`。
fn target_std_installed(tc_cfg: &RustToolchainConfig, triple: &str) -> bool {
    let Ok(output) = Command::new("rustc")
        .arg(tc_cfg.plus_arg())
        .args(["--print", "target-libdir", "--target", triple])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let dir_text = String::from_utf8_lossy(&output.stdout);
    let dir = PathBuf::from(dir_text.trim());
    if !(has_rlib(&dir, "libcore-") && has_rlib(&dir, "liballoc-")) {
        return false;
    }
    match tc_cfg.allocator() {
        Allocator::Std => has_rlib(&dir, "libstd-"),
        Allocator::Talc | Allocator::Libc => true,
    }
}

/// 构造将临时工程编译为 LLVM IR 的 cargo 命令。
pub(super) fn cargo_command(project: &IrProject, tc_cfg: &RustToolchainConfig) -> Command {
    let target = effective_target(tc_cfg);
    let needs_build_std = target
        .as_deref()
        .is_some_and(|triple| !target_std_installed(tc_cfg, triple));

    let mut cmd = Command::new("cargo");
    cmd.arg(tc_cfg.plus_arg()).arg("rustc");
    if needs_build_std {
        let std_crates = match tc_cfg.allocator() {
            Allocator::Std => "std,panic_abort,core,alloc",
            Allocator::Talc | Allocator::Libc => "core,alloc",
        };
        cmd.arg("-Z").arg(format!("build-std={std_crates}"));
    }
    cmd.arg("--release")
        .arg("--manifest-path")
        .arg(&project.manifest_path);
    if let Some(triple) = target.as_deref() {
        cmd.arg("--target").arg(triple);
    }
    cmd.arg("--")
        .arg(format!("--emit=llvm-ir={}", project.ll_path.display()));
    cmd.current_dir(&project.dir)
        .env("CARGO_TARGET_DIR", &project.shared_target_dir)
        .env("CARGO_INCREMENTAL", "0")
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTC")
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .env_remove("CARGO_MAKEFLAGS");
    if needs_build_std {
        cmd.env("RUSTC_BOOTSTRAP", "1");
    }
    cmd
}
