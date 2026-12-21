// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rs2ir/cache.rs

//! 共享 `target_cache` 的并发锁、Cargo.lock 缓存与单元产物清理。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::project::IrProject;

/// 串行化共享 `target_cache` 的编译与清理。
static TARGET_CACHE_LOCK: Mutex<()> = Mutex::new(());

/// 持锁执行编译；退出时先清理当前单元产物再释放锁。
pub(super) fn with_target_cache<T>(
    project: &IrProject,
    f: impl FnOnce(&IrProject) -> Result<T, String>,
) -> Result<T, String> {
    let _lock = TARGET_CACHE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _target_cleanup = TargetCleanupGuard {
        release_dir: &project.release_dir,
        unit_prefix: &project.unit,
    };
    f(project)
}

/// 将工具链 / target 等任意字符串归一化为安全缓存标签。
pub(super) fn sanitize_cache_tag(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// 分配器对应的 `Cargo.lock` 缓存文件路径。
pub(super) fn cargo_lock_cache_path(shared_target_dir: &Path, alloc_tag: &str) -> PathBuf {
    shared_target_dir.join(format!("Cargo.lock.{alloc_tag}.cache"))
}

/// 若已有锁缓存则复制到临时工程中。
pub(super) fn restore_cargo_lock(project: &IrProject, cache_path: &Path) {
    let cargo_lock = project.dir.join("Cargo.lock");
    if cache_path.is_file() {
        let _ = fs::copy(cache_path, &cargo_lock);
    }
}

/// 首次编译成功后原子写回锁缓存，供后续 CGU 复用。
pub(super) fn persist_cargo_lock(project: &IrProject, alloc_tag: &str, cache_path: &Path) {
    let cargo_lock = project.dir.join("Cargo.lock");
    if !cache_path.exists() && cargo_lock.is_file() {
        let tmp_lock = project
            .shared_target_dir
            .join(format!("Cargo.lock.{alloc_tag}.tmp.{}", project.unit));
        if fs::copy(&cargo_lock, &tmp_lock).is_ok() {
            let _ = fs::rename(&tmp_lock, cache_path);
            let _ = fs::remove_file(&tmp_lock);
        }
    }
}

#[inline]
fn is_unit_artifact(file_name: &str, prefix: &str) -> bool {
    file_name
        .strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-') || rest.starts_with('.'))
}

/// 持锁期间清理 `target_cache` 中当前单元的产物。
struct TargetCleanupGuard<'a> {
    release_dir: &'a Path,
    unit_prefix: &'a str,
}

impl Drop for TargetCleanupGuard<'_> {
    fn drop(&mut self) {
        let lib_prefix = format!("lib{}", self.unit_prefix);
        let subdirs = [
            self.release_dir.to_path_buf(),
            self.release_dir.join("deps"),
            self.release_dir.join("build"),
            self.release_dir.join(".fingerprint"),
        ];

        for dir in subdirs {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && (is_unit_artifact(name, self.unit_prefix)
                        || is_unit_artifact(name, &lib_prefix))
                {
                    if path.is_dir() {
                        let _ = fs::remove_dir_all(path);
                    } else {
                        let _ = fs::remove_file(path);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_unit_artifact() {
        let prefix = "ir_unit_100_1_99";
        assert!(is_unit_artifact("ir_unit_100_1_99", prefix));
        assert!(is_unit_artifact("ir_unit_100_1_99.d", prefix));
        assert!(is_unit_artifact("ir_unit_100_1_99-a1b2c3d4.rlib", prefix));
        assert!(!is_unit_artifact("ir_unit_100_1_990.d", prefix));
        assert!(!is_unit_artifact("ir_unit_100_1_99_extra", prefix));
    }
}
