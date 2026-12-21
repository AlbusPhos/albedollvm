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
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use lib_unknown::rand::core::random;

use super::build::effective_target;
use crate::utils::conf::rust_toolchain::RustToolchainConfig;

static UNIT_SEQ: AtomicUsize = AtomicUsize::new(0);

/// 创建并规范化构建根目录。
pub(super) fn resolve_build_root(tc_cfg: &RustToolchainConfig) -> Result<PathBuf, String> {
    let raw_root = PathBuf::from(tc_cfg.target_dir());
    fs::create_dir_all(&raw_root)
        .map_err(|err| format!("无法创建构建根目录 {}: {err}", raw_root.display()))?;
    let root = fs::canonicalize(&raw_root)
        .map_err(|err| format!("无法解析构建目录绝对路径 {}: {err}", raw_root.display()))?;
    let meta = fs::symlink_metadata(&root)
        .map_err(|err| format!("无法读取构建根目录 {}: {err}", root.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(format!("构建根目录 {} 不是普通目录", root.display()));
    }
    Ok(root)
}

/// 创建并校验共享 `target_cache` 目录（拒绝符号链接并确认位于构建根目录内）。
pub(super) fn prepare_shared_target_dir(build_root: &Path) -> Result<PathBuf, String> {
    let raw = build_root.join("target_cache");
    match fs::create_dir(&raw) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(&raw)
                .map_err(|err| format!("无法检查共享 target 缓存 {}: {err}", raw.display()))?;
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(format!(
                    "共享 target 缓存路径 {} 不是普通目录（拒绝符号链接）",
                    raw.display()
                ));
            }
        }
        Err(err) => return Err(format!("无法创建共享 target 缓存 {}: {err}", raw.display())),
    }
    let canonical = fs::canonicalize(&raw)
        .map_err(|err| format!("无法解析共享 target 缓存 {}: {err}", raw.display()))?;
    if canonical != raw || canonical == build_root || !canonical.starts_with(build_root) {
        return Err(format!(
            "共享 target 缓存 {} 不在构建根目录 {} 内或经过符号链接",
            canonical.display(),
            build_root.display()
        ));
    }
    Ok(canonical)
}

/// 使用 `create_dir` 独占创建单元目录；名称冲突时换名重试并拒绝符号链接。
fn create_unit_dir(build_root: &Path, prefix: &str) -> Result<(String, PathBuf), String> {
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = UNIT_SEQ.fetch_add(1, Ordering::Relaxed);
        let unit = format!("{prefix}_{pid}_{seq}_{}", random::<usize>());
        let dir = build_root.join(&unit);
        match fs::create_dir(&dir) {
            Ok(()) => {
                let meta = fs::symlink_metadata(&dir)
                    .map_err(|err| format!("无法检查临时工程目录 {}: {err}", dir.display()))?;
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(format!("临时工程目录 {} 不是普通目录", dir.display()));
                }
                let canonical = fs::canonicalize(&dir)
                    .map_err(|err| format!("无法解析临时工程目录 {}: {err}", dir.display()))?;
                if canonical.parent() != Some(build_root) || !canonical.starts_with(build_root) {
                    let _ = fs::remove_dir(&dir);
                    return Err(format!(
                        "临时工程目录 {} 不在构建根目录 {} 内或经过符号链接",
                        canonical.display(),
                        build_root.display()
                    ));
                }
                return Ok((unit, canonical));
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!("无法独占创建临时工程目录 {}: {err}", dir.display()));
            }
        }
    }
    Err(format!("无法为临时工程前缀 '{prefix}' 分配唯一目录"))
}

/// 一个按 `target_dir` 隔离的临时 IR 编译工程；Drop 时仅清理自身单元目录。
pub(super) struct IrProject {
    pub(super) unit: String,
    pub(super) dir: PathBuf,
    pub(super) src_dir: PathBuf,
    pub(super) manifest_path: PathBuf,
    pub(super) ll_path: PathBuf,
    pub(super) shared_target_dir: PathBuf,
    pub(super) release_dir: PathBuf,
    pub(super) build_root: PathBuf,
}

impl IrProject {
    /// 按 `prefix` 生成唯一单元名并独占创建临时工程目录。
    pub(super) fn create(tc_cfg: &RustToolchainConfig, prefix: &str) -> Result<Self, String> {
        let build_root = resolve_build_root(tc_cfg)?;
        let shared_target_dir = prepare_shared_target_dir(&build_root)?;
        let (unit, dir) = create_unit_dir(&build_root, prefix)?;
        let src_dir = dir.join("src");
        let manifest_path = dir.join("Cargo.toml");
        let ll_path = dir.join("out.ll");
        let release_dir = match effective_target(tc_cfg).as_deref() {
            Some(triple) => shared_target_dir.join(triple).join("release"),
            None => shared_target_dir.join("release"),
        };
        if release_dir == shared_target_dir || !release_dir.starts_with(&shared_target_dir) {
            let _ = fs::remove_dir_all(&dir);
            return Err(format!(
                "临时工程 release 目录 {} 不在共享 target 缓存 {} 内",
                release_dir.display(),
                shared_target_dir.display()
            ));
        }

        let project = Self {
            unit,
            dir,
            src_dir,
            manifest_path,
            ll_path,
            shared_target_dir,
            release_dir,
            build_root,
        };
        fs::create_dir(&project.src_dir)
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
        let Ok(meta) = fs::symlink_metadata(&self.dir) else {
            return;
        };
        if meta.file_type().is_symlink()
            || !meta.file_type().is_dir()
            || self.dir.parent() != Some(self.build_root.as_path())
        {
            return;
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "albedollvm_project_test_{tag}_{}_{}",
            std::process::id(),
            random::<usize>()
        ));
        fs::create_dir_all(&path).expect("创建测试目录");
        path
    }

    #[test]
    fn unit_dirs_are_exclusive_and_canonical() {
        let root = temp_root("unit");
        let canonical_root = fs::canonicalize(&root).expect("canonicalize root");
        let (unit1, dir1) = create_unit_dir(&canonical_root, "unit").expect("创建单元 1");
        let (unit2, dir2) = create_unit_dir(&canonical_root, "unit").expect("创建单元 2");
        assert_ne!(unit1, unit2);
        assert_ne!(dir1, dir2);
        assert_eq!(dir1.parent(), Some(canonical_root.as_path()));
        assert_eq!(dir2.parent(), Some(canonical_root.as_path()));
        assert!(dir1.is_dir() && dir2.is_dir());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_shared_target_symlink() {
        let root = temp_root("symlink");
        let external = temp_root("external");
        std::os::unix::fs::symlink(&external, root.join("target_cache")).expect("创建符号链接");
        assert!(prepare_shared_target_dir(&root).is_err());
        let _ = fs::remove_file(root.join("target_cache"));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&external);
    }
}
