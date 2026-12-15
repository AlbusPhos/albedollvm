// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rs2ir/build.rs

//! cargo / rustc 命令构造与统一的环境变量清洗。

use std::process::Command;

use super::project::IrProject;
use crate::utils::conf::rust_toolchain::RustToolchainConfig;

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

/// 构造将临时工程编译为 LLVM IR 的 cargo 命令。
pub(super) fn cargo_command(project: &IrProject, tc_cfg: &RustToolchainConfig) -> Command {
    let mut cmd = Command::new("cargo");
    cmd.arg(tc_cfg.plus_arg())
        .arg("rustc")
        .arg("--release")
        .arg("--manifest-path")
        .arg(&project.manifest_path);
    if let Some(triple) = effective_target(tc_cfg).as_deref() {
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
    cmd
}
