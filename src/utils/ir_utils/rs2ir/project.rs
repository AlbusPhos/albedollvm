// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rs2ir/project.rs

//! 临时 Cargo 工程脚手架：目录布局、源码写入与退出清理。

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use lib_unknown::rand::core::random;

use super::build::effective_target;
use crate::utils::conf::rust_toolchain::RustToolchainConfig;

static UNIT_SEQ: AtomicUsize = AtomicUsize::new(0);

/// 创建并规范化构建根目录。
pub(super) fn resolve_build_root(tc_cfg: &RustToolchainConfig) -> Result<PathBuf, String> {
    let raw_build_dir = PathBuf::from(tc_cfg.target_dir());
    fs::create_dir_all(&raw_build_dir)
        .map_err(|err| format!("无法创建构建根目录 {}: {err}", raw_build_dir.display()))?;
    fs::canonicalize(&raw_build_dir).map_err(|err| {
        format!(
            "无法解析构建目录绝对路径 {}: {err}",
            raw_build_dir.display()
        )
    })
}

/// 一个按 `target_dir` 隔离的临时 IR 编译工程；Drop 时清理整个目录。
pub(super) struct IrProject {
    pub(super) unit: String,
    pub(super) dir: PathBuf,
    pub(super) src_dir: PathBuf,
    pub(super) manifest_path: PathBuf,
    pub(super) ll_path: PathBuf,
    pub(super) shared_target_dir: PathBuf,
    pub(super) release_dir: PathBuf,
}

impl IrProject {
    /// 按 `prefix` 生成唯一单元名并创建临时工程目录。
    pub(super) fn create(tc_cfg: &RustToolchainConfig, prefix: &str) -> Result<Self, String> {
        let build_dir = resolve_build_root(tc_cfg)?;
        let pid = std::process::id();
        let seq = UNIT_SEQ.fetch_add(1, Ordering::Relaxed);
        let unit = format!("{prefix}_{pid}_{seq}_{}", random::<usize>());
        let dir = build_dir.join(&unit);
        let src_dir = dir.join("src");
        let manifest_path = dir.join("Cargo.toml");
        let ll_path = dir.join("out.ll");
        let shared_target_dir = build_dir.join("target_cache");
        let release_dir = match effective_target(tc_cfg).as_deref() {
            Some(triple) => shared_target_dir.join(triple).join("release"),
            None => shared_target_dir.join("release"),
        };

        fs::create_dir_all(&dir)
            .map_err(|err| format!("无法创建临时工程目录 {}: {err}", dir.display()))?;
        let project = Self {
            unit,
            dir,
            src_dir,
            manifest_path,
            ll_path,
            shared_target_dir,
            release_dir,
        };
        fs::create_dir_all(&project.src_dir)
            .map_err(|err| format!("无法创建临时工程目录 {}: {err}", project.src_dir.display()))?;
        Ok(project)
    }

    /// 写入 `Cargo.toml`。
    pub(super) fn write_manifest(&self, content: &str) -> Result<(), String> {
        fs::write(&self.manifest_path, content)
            .map_err(|err| format!("写入 Cargo.toml 失败: {err}"))
    }

    /// 写入 `src/lib.rs`。
    pub(super) fn write_lib_rs(&self, content: &str) -> Result<(), String> {
        fs::write(self.src_dir.join("lib.rs"), content)
            .map_err(|err| format!("写入 src/lib.rs 失败: {err}"))
    }
}

impl Drop for IrProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
