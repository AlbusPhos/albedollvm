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
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use super::TAG;
use super::project::IrProject;
use crate::pwarn;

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
        shared_target_dir: &project.shared_target_dir,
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

/// 额外依赖的稳定 FNV-1a 64 哈希（16 位小写 hex），用于隔离独立锁缓存。
pub(super) fn extra_deps_hash(extra_deps: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in extra_deps.as_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// 分配器 + 额外依赖标签对应的 `Cargo.lock` 缓存文件路径。
pub(super) fn cargo_lock_cache_path(shared_target_dir: &Path, alloc_tag: &str) -> PathBuf {
    shared_target_dir.join(format!("Cargo.lock.{alloc_tag}.cache"))
}

fn valid_cache_bytes(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
        return None;
    }
    Some(bytes)
}

/// 若已有有效锁缓存则复制到临时工程中并返回是否恢复成功。
pub(super) fn restore_cargo_lock(project: &IrProject, cache_path: &Path) -> bool {
    match fs::symlink_metadata(cache_path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
            pwarn!(
                TAG,
                "Cargo.lock 缓存 {} 不是普通文件，已删除并重新解析",
                cache_path.display()
            );
            let _ = fs::remove_file(cache_path);
            return false;
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => return false,
        Err(err) => {
            pwarn!(
                TAG,
                "检查 Cargo.lock 缓存 {} 失败，将重新解析: {}",
                cache_path.display(),
                err
            );
            let _ = fs::remove_file(cache_path);
            return false;
        }
    }
    let Some(bytes) = valid_cache_bytes(cache_path) else {
        pwarn!(
            TAG,
            "Cargo.lock 缓存 {} 为空或不可读，已删除并重新解析",
            cache_path.display()
        );
        let _ = fs::remove_file(cache_path);
        return false;
    };
    let cargo_lock = project.dir.join("Cargo.lock");
    if let Err(err) = fs::write(&cargo_lock, &bytes) {
        pwarn!(
            TAG,
            "写入临时工程 Cargo.lock {} 失败，将重新解析: {}",
            cargo_lock.display(),
            err
        );
        return false;
    }
    true
}

/// 使锁缓存失效：清理缓存文件与临时工程内已恢复的 `Cargo.lock`。
pub(super) fn invalidate_cargo_lock_cache(project: &IrProject, cache_path: &Path) {
    let _ = fs::remove_file(cache_path);
    let _ = fs::remove_file(project.dir.join("Cargo.lock"));
}

/// 首次编译成功后原子写回锁缓存，供后续 CGU 复用。
pub(super) fn persist_cargo_lock(project: &IrProject, alloc_tag: &str, cache_path: &Path) {
    if valid_cache_bytes(cache_path).is_some() {
        return;
    }
    let cargo_lock = project.dir.join("Cargo.lock");
    let Ok(meta) = fs::symlink_metadata(&cargo_lock) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return;
    }
    let Ok(bytes) = fs::read(&cargo_lock) else {
        return;
    };
    if bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
        return;
    }
    let tmp_lock = project
        .shared_target_dir
        .join(format!("Cargo.lock.{alloc_tag}.tmp.{}", project.unit));
    if fs::write(&tmp_lock, &bytes).is_ok() {
        let _ = fs::rename(&tmp_lock, cache_path);
        let _ = fs::remove_file(&tmp_lock);
    }
}

#[inline]
fn is_unit_artifact(file_name: &str, prefix: &str) -> bool {
    file_name
        .strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-') || rest.starts_with('.'))
}

/// 校验清理目标位于 `shared_target_dir` 内，且路径各段都不是符号链接。
fn is_safe_cleanup_dir(shared_target_dir: &Path, dir: &Path) -> bool {
    if dir == shared_target_dir || !dir.starts_with(shared_target_dir) {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(shared_target_dir) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return false;
    }
    let Ok(relative) = dir.strip_prefix(shared_target_dir) else {
        return false;
    };
    let mut current = shared_target_dir.to_path_buf();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return false;
        };
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return false;
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => return true,
            Err(_) => return false,
        }
    }
    true
}

/// 持锁期间清理 `target_cache` 中当前单元的产物。
struct TargetCleanupGuard<'a> {
    shared_target_dir: &'a Path,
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
            if !is_safe_cleanup_dir(self.shared_target_dir, &dir) {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if !is_unit_artifact(&name, self.unit_prefix)
                    && !is_unit_artifact(&name, &lib_prefix)
                {
                    continue;
                }
                let path = entry.path();
                if !path.starts_with(&dir) {
                    continue;
                }
                if file_type.is_dir() {
                    let _ = fs::remove_dir_all(&path);
                } else {
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "albedollvm_rs2ir_test_{tag}_{}_{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("创建测试目录");
        path
    }

    fn fake_project(dir: &Path) -> IrProject {
        let build_root = dir.to_path_buf();
        let shared = build_root.join("target_cache");
        fs::create_dir_all(&shared).expect("创建 target_cache");
        let unit_dir = build_root.join("unit");
        fs::create_dir_all(unit_dir.join("src")).expect("创建临时工程目录");
        IrProject {
            unit: "ir_unit_test".to_owned(),
            dir: unit_dir.clone(),
            src_dir: unit_dir.join("src"),
            manifest_path: unit_dir.join("Cargo.toml"),
            ll_path: unit_dir.join("out.ll"),
            release_dir: shared.join("release"),
            shared_target_dir: shared,
            build_root,
        }
    }

    #[test]
    fn test_is_unit_artifact() {
        let prefix = "ir_unit_100_1_99";
        assert!(is_unit_artifact("ir_unit_100_1_99", prefix));
        assert!(is_unit_artifact("ir_unit_100_1_99.d", prefix));
        assert!(is_unit_artifact("ir_unit_100_1_99-a1b2c3d4.rlib", prefix));
        assert!(!is_unit_artifact("ir_unit_100_1_990.d", prefix));
        assert!(!is_unit_artifact("ir_unit_100_1_99_extra", prefix));
    }

    #[test]
    fn extra_deps_hash_is_stable_and_distinct() {
        let predicates = r#"lib-unknown-opaque = { version = "0.8.1", default-features = false }"#;
        let splitmix = r#"lib-unknown-rand = { version = "0.8.1", default-features = false, features = ["rand-splitmix64"] }"#;
        let xoshiro = r#"lib-unknown-rand = { version = "0.8.1", default-features = false, features = ["rand-xoshiro"] }"#;
        assert_eq!(extra_deps_hash(predicates), extra_deps_hash(predicates));
        assert_ne!(extra_deps_hash(splitmix), extra_deps_hash(xoshiro));
        assert_ne!(extra_deps_hash(predicates), extra_deps_hash(splitmix));
        assert_eq!(extra_deps_hash(predicates).len(), 16);
        assert!(
            extra_deps_hash(predicates)
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        );
    }

    #[test]
    fn cargo_lock_cache_restore_validates_and_cleans() {
        let root = temp_dir("lock_cache");
        let project = fake_project(&root);
        let cache_path = cargo_lock_cache_path(&project.shared_target_dir, "talc");
        assert!(!restore_cargo_lock(&project, &cache_path));

        fs::write(&cache_path, b"   \n").expect("写入空缓存");
        assert!(!restore_cargo_lock(&project, &cache_path));
        assert!(!cache_path.exists(), "空白缓存应当被删除");

        fs::write(&cache_path, b"version = 4\n").expect("写入有效缓存");
        assert!(restore_cargo_lock(&project, &cache_path));
        assert_eq!(
            fs::read(project.dir.join("Cargo.lock")).expect("读取恢复的锁"),
            b"version = 4\n"
        );
        invalidate_cargo_lock_cache(&project, &cache_path);
        assert!(!cache_path.exists());
        assert!(!project.dir.join("Cargo.lock").exists());

        fs::write(project.dir.join("Cargo.lock"), b"version = 4\n").expect("写入工程锁");
        persist_cargo_lock(&project, "talc", &cache_path);
        assert_eq!(fs::read(&cache_path).expect("读取缓存锁"), b"version = 4\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cleanup_guard_removes_only_unit_artifacts() {
        let root = temp_dir("cleanup");
        let project = fake_project(&root);
        let release = &project.release_dir;
        fs::create_dir_all(release.join("deps")).expect("创建 deps");
        fs::write(release.join("libir_unit_test-abc.rlib"), b"x").expect("写入单元产物");
        fs::write(release.join("libother.rlib"), b"y").expect("写入其他产物");
        fs::write(release.join("deps/ir_unit_test.d"), b"z").expect("写入 deps 产物");

        {
            let _guard = TargetCleanupGuard {
                shared_target_dir: &project.shared_target_dir,
                release_dir: &project.release_dir,
                unit_prefix: &project.unit,
            };
        }
        assert!(!release.join("libir_unit_test-abc.rlib").exists());
        assert!(!release.join("deps/ir_unit_test.d").exists());
        assert!(release.join("libother.rlib").exists());
        assert!(release.exists(), "不得删除整个 release / triple 目录");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_guard_does_not_follow_symlinks() {
        let root = temp_dir("cleanup_link");
        let external = temp_dir("external");
        let project = fake_project(&root);
        fs::create_dir_all(&project.shared_target_dir).expect("创建 target_cache");
        let target = external.clone();
        std::os::unix::fs::symlink(&target, &project.release_dir).expect("创建 release 符号链接");
        fs::write(external.join("libir_unit_test-abc.rlib"), b"keep").expect("写入外部文件");

        {
            let _guard = TargetCleanupGuard {
                shared_target_dir: &project.shared_target_dir,
                release_dir: &project.release_dir,
                unit_prefix: &project.unit,
            };
        }
        assert!(
            external.join("libir_unit_test-abc.rlib").exists(),
            "清理守卫不得跟随符号链接删除外部文件"
        );
        let _ = fs::remove_file(&project.release_dir);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&external);
    }
}
