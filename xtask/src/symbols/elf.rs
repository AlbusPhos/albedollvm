// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/symbols/elf.rs

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use object::{Object, ObjectKind, ObjectSymbol, SymbolFlags, SymbolKind};
use walkdir::WalkDir;

use super::util::is_c_abi_name;

/// 与 `lib-unknown-sys` 的 `sys-auto-open` 扫描目录保持一致。
///
/// 只扫描这些目录的**顶层** `.so` 文件，不递归；这与运行时
/// `scan_dir` 的行为一致。Android 分区目录通常不存在于 CI 主机，
/// 由 `--ndk-dir` 补充 bionic 导出。
const RESOLVER_DIRS: &[&str] = &[
    "/lib",
    "/lib32",
    "/lib64",
    "/libx32",
    "/usr/lib",
    "/usr/lib32",
    "/usr/lib64",
    "/usr/libx32",
    "/lib/x86_64-linux-gnu",
    "/usr/lib/x86_64-linux-gnu",
    "/lib/i386-linux-gnu",
    "/usr/lib/i386-linux-gnu",
    "/lib/aarch64-linux-gnu",
    "/usr/lib/aarch64-linux-gnu",
    "/lib/arm-linux-gnueabihf",
    "/usr/lib/arm-linux-gnueabihf",
    "/lib/arm-linux-gnueabi",
    "/usr/lib/arm-linux-gnueabi",
    "/lib/riscv64-linux-gnu",
    "/usr/lib/riscv64-linux-gnu",
    "/lib/loongarch64-linux-gnu",
    "/usr/lib/loongarch64-linux-gnu",
    "/lib/powerpc64le-linux-gnu",
    "/usr/lib/powerpc64le-linux-gnu",
    "/lib/s390x-linux-gnu",
    "/usr/lib/s390x-linux-gnu",
    "/system/lib",
    "/system/lib64",
    "/system_ext/lib",
    "/system_ext/lib64",
    "/vendor/lib",
    "/vendor/lib64",
    "/odm/lib",
    "/odm/lib64",
    "/product/lib",
    "/product/lib64",
    "/apex/com.android.runtime/lib",
    "/apex/com.android.runtime/lib64",
    "/apex/com.android.runtime/lib/bionic",
    "/apex/com.android.runtime/lib64/bionic",
    "/apex/com.android.art/lib",
    "/apex/com.android.art/lib64",
];

/// 扫描一个 rootfs 下与 resolver 相同的系统库目录。
pub(crate) fn collect_system_root(root: &Path) -> Result<BTreeSet<String>> {
    if !root.is_dir() {
        anyhow::bail!("系统根目录不存在: {}", root.display());
    }
    let mut paths = Vec::new();
    for dir in RESOLVER_DIRS {
        let dir = root.join(dir.trim_start_matches('/'));
        collect_so_paths(&dir, &mut paths);
    }
    Ok(collect_elf_paths(paths))
}

/// 扫描额外的系统库目录（例如 musl 工具链目录）。
///
/// 候选规则与 resolver 的 `sys-auto-open` 一致：只接受 `.so` / `.so.*`。
pub(crate) fn collect_extra_dir(dir: &Path) -> Result<BTreeSet<String>> {
    if !dir.is_dir() {
        anyhow::bail!("额外库目录不存在: {}", dir.display());
    }
    let mut paths = Vec::new();
    collect_so_paths(dir, &mut paths);
    Ok(collect_elf_paths(paths))
}

/// 扫描 Android NDK 的 sysroot：bionic 等价于 Android 的 resolver 范围。
pub(crate) fn collect_ndk(root: &Path) -> Result<BTreeSet<String>> {
    if !root.is_dir() {
        anyhow::bail!("Android NDK 目录不存在: {}", root.display());
    }
    let mut paths = Vec::new();
    for entry in WalkDir::new(root).follow_links(false) {
        let entry = entry.with_context(|| format!("遍历 Android NDK 失败: {}", root.display()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.into_path();
        if !path.to_string_lossy().contains("sysroot") {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if is_so_name(name) {
            paths.push(path);
        }
    }
    Ok(collect_elf_paths(paths))
}

fn collect_so_paths(dir: &Path, paths: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if is_so_name(name) {
            paths.push(path);
        }
    }
}

/// 与 `lib-unknown-sys` 的 `is_candidate` 对齐。
#[inline]
fn is_so_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && (name.ends_with(".so") || name.contains(".so."))
}

fn collect_elf_paths(paths: Vec<PathBuf>) -> BTreeSet<String> {
    let mut symbols = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for path in paths {
        let resolved = fs::canonicalize(&path).unwrap_or(path);
        if !seen.insert(resolved.clone()) {
            continue;
        }
        collect_elf_file(&resolved, &mut symbols);
    }
    symbols
}

fn collect_elf_file(path: &Path, symbols: &mut BTreeSet<String>) {
    let Ok(data) = fs::read(path) else {
        return;
    };
    let Ok(file) = object::File::parse(&*data) else {
        return;
    };
    if !matches!(file.kind(), ObjectKind::Dynamic | ObjectKind::Executable) {
        return;
    }
    for symbol in file.dynamic_symbols() {
        if !resolver_can_resolve(&symbol) {
            continue;
        }
        let Ok(name) = symbol.name() else {
            continue;
        };
        if is_c_abi_name(name) {
            symbols.insert(name.to_owned());
        }
    }
}

/// 复刻 `lib-unknown-sys::unix::resolve::lookup::finalize` 的接受条件。
///
/// 白名单必须是 resolver 成功域的子集：TLS、地址 0、hidden/internal
/// 可见性、非 GLOBAL/WEAK/GNU_UNIQUE binding 都不能进入。
fn resolver_can_resolve(symbol: &object::Symbol<'_, '_>) -> bool {
    if symbol.is_undefined() || symbol.is_local() || symbol.is_common() {
        return false;
    }
    if symbol.kind() == SymbolKind::Tls || symbol.address() == 0 {
        return false;
    }

    let flags = symbol.flags();
    if let Some(visibility) = flags.elf_visibility()
        && !matches!(visibility, 0 | 3)
    {
        // STV_DEFAULT = 0, STV_PROTECTED = 3
        return false;
    }
    if let SymbolFlags::Elf { st_info, .. } = flags
        && !matches!(st_info >> 4, 1 | 2 | 10)
    {
        // STB_GLOBAL = 1, STB_WEAK = 2, STB_GNU_UNIQUE = 10
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_names_match_resolver_auto_open() {
        assert!(is_so_name("libc.so.6"));
        assert!(is_so_name("libfoo.so"));
        assert!(is_so_name("libfoo.so.1"));
        assert!(!is_so_name("foo.socket"));
        assert!(!is_so_name(".hidden.so"));
        assert!(!is_so_name("libfoo.a"));
    }
}
