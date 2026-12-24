// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/symbols/elf.rs

//! ELF / NDK 系统库导出符号抓取与过滤。

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use object::{Object, ObjectKind, ObjectSymbol, SymbolFlags, SymbolKind};
use walkdir::WalkDir;

use super::util::{CollectedSymbols, ScanStats, finish_collected, is_c_abi_name};

/// 与 `lib-unknown-sys` 的 `sys-auto-open` 扫描目录一致，只扫顶层 `.so` / `.so.*`
/// 文件名条目（不排除 libc / ld；已加载 libc 符号仍需白名单）。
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
pub(crate) fn collect_system_root(root: &Path, max_skipped: usize) -> Result<CollectedSymbols> {
    if !root.is_dir() {
        bail!("系统根目录不存在: {}", root.display());
    }
    let mut paths = Vec::new();
    for dir in RESOLVER_DIRS {
        let dir = root.join(dir.trim_start_matches('/'));
        collect_so_paths(&dir, &mut paths)?;
    }
    let (symbols, stats) = collect_elf_paths(paths);
    finish_collected(
        &format!("ELF 系统根目录 {}", root.display()),
        symbols,
        stats,
        max_skipped,
    )
}

/// 扫描额外的系统库目录（如 musl），只接受 `.so` / `.so.*`。
pub(crate) fn collect_extra_dir(dir: &Path, max_skipped: usize) -> Result<CollectedSymbols> {
    if !dir.is_dir() {
        bail!("额外库目录不存在: {}", dir.display());
    }
    let mut paths = Vec::new();
    collect_so_paths(dir, &mut paths)?;
    let (symbols, stats) = collect_elf_paths(paths);
    finish_collected(
        &format!("ELF 额外库目录 {}", dir.display()),
        symbols,
        stats,
        max_skipped,
    )
}

/// 递归扫描 Android NDK 中路径包含 `sysroot` 的共享库并收集 ELF C ABI 符号。
pub(crate) fn collect_ndk(root: &Path, max_skipped: usize) -> Result<CollectedSymbols> {
    if !root.is_dir() {
        bail!("Android NDK 目录不存在: {}", root.display());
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
    let (symbols, stats) = collect_elf_paths(paths);
    finish_collected(
        &format!("ELF Android NDK {}", root.display()),
        symbols,
        stats,
        max_skipped,
    )
}

fn collect_so_paths(dir: &Path, paths: &mut Vec<PathBuf>) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(err).with_context(|| format!("无法读取符号目录 {}", dir.display()));
        }
    };
    for entry in entries {
        let entry = entry.with_context(|| format!("读取符号目录 {} 失败", dir.display()))?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if is_so_name(name) {
            paths.push(path);
        }
    }
    Ok(())
}

/// 仅按文件名筛选 `.so` / `.so.*`（不排除 libc / ld），与 `lib-unknown-sys`
/// 的扩展名判定一致；实际可解析性由符号级 `resolver_can_resolve` 过滤。
#[inline]
fn is_so_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && (name.ends_with(".so") || name.contains(".so."))
}

fn collect_elf_paths(paths: Vec<PathBuf>) -> (BTreeSet<String>, ScanStats) {
    let mut symbols = BTreeSet::new();
    let mut stats = ScanStats::default();
    let mut seen = BTreeSet::new();
    for path in paths {
        let resolved = fs::canonicalize(&path).unwrap_or(path);
        if !seen.insert(resolved.clone()) {
            continue;
        }
        collect_elf_file(&resolved, &mut symbols, &mut stats);
    }
    (symbols, stats)
}

/// 常见发行版把 `libc.so` 等写成 GNU ld 链接脚本，这类非对象文件按跳过统计。
fn looks_like_linker_script(data: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(data) else {
        return false;
    };
    let trimmed = text.trim_start();
    trimmed.starts_with("/* GNU ld script")
        || trimmed.starts_with("OUTPUT_FORMAT")
        || trimmed.starts_with("GROUP")
        || trimmed.starts_with("INPUT")
        || trimmed.starts_with("SECTIONS")
}

fn collect_elf_file(path: &Path, symbols: &mut BTreeSet<String>, stats: &mut ScanStats) {
    stats.scanned += 1;
    let Ok(data) = fs::read(path) else {
        stats.skipped += 1;
        return;
    };
    if !data.starts_with(b"\x7fELF") {
        if looks_like_linker_script(&data) {
            stats.skipped += 1;
        } else {
            stats.parse_failures += 1;
        }
        return;
    }
    let Ok(file) = object::File::parse(&*data) else {
        stats.parse_failures += 1;
        return;
    };
    if !matches!(file.kind(), ObjectKind::Dynamic | ObjectKind::Executable) {
        stats.skipped += 1;
        return;
    }
    stats.parsed += 1;
    for symbol in file.dynamic_symbols() {
        if !resolver_can_resolve(&symbol) {
            continue;
        }
        let Ok(name) = symbol.name() else {
            stats.skipped_symbols += 1;
            continue;
        };
        if is_c_abi_name(name) {
            symbols.insert(name.to_owned());
        }
    }
}

/// 对齐 `lib-unknown-sys` 的 `finalize` 条件：排除未定义、local、common、TLS、
/// 地址 0、受限可见性与非法 binding。
fn resolver_can_resolve(symbol: &object::Symbol<'_, '_>) -> bool {
    if symbol.is_undefined() || symbol.is_local() || symbol.is_common() {
        return false;
    }
    if symbol.kind() == SymbolKind::Tls || symbol.address() == 0 {
        return false;
    }

    let flags = symbol.flags();
    if let Some(visibility) = flags.elf_visibility()
        && !matches!(visibility.0, 0 | 3)
    {
        // STV_DEFAULT = 0, STV_PROTECTED = 3
        return false;
    }
    if let SymbolFlags::Elf { st_info, .. } = flags
        && !matches!(st_info.st_bind().0, 1 | 2 | 10)
    {
        // STB_GLOBAL = 1, STB_WEAK = 2, STB_GNU_UNIQUE = 10
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbols::util::MAX_SKIPPED_FILES;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "albedollvm_elf_test_{tag}_{}_{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("创建测试目录");
        dir
    }

    #[test]
    fn so_names_match_resolver_extension_filter() {
        assert!(is_so_name("libc.so.6"));
        assert!(is_so_name("libfoo.so"));
        assert!(is_so_name("libfoo.so.1"));
        assert!(!is_so_name("foo.socket"));
        assert!(!is_so_name(".hidden.so"));
        assert!(!is_so_name("libfoo.a"));
    }

    #[test]
    fn corrupt_so_fails_instead_of_silently_skipping() {
        let dir = temp_dir("corrupt");
        fs::write(dir.join("libbad.so"), b"not an ELF object\n").expect("写入损坏对象");
        let err = collect_extra_dir(&dir, MAX_SKIPPED_FILES)
            .expect_err("损坏 .so 必须报错而不是静默跳过");
        assert!(
            err.to_string().contains("解析失败"),
            "错误应当报告解析失败统计: {err}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ld_script_is_reported_as_skipped_without_failing() {
        let dir = temp_dir("ldscript");
        fs::write(
            dir.join("libc.so"),
            b"/* GNU ld script */\nOUTPUT_FORMAT(elf64-x86-64)\n",
        )
        .expect("写入链接脚本");
        let collected =
            collect_extra_dir(&dir, MAX_SKIPPED_FILES).expect("ld 链接脚本应当按跳过统计");
        assert!(collected.symbols.is_empty());
        assert_eq!(collected.stats.skipped, 1);
        assert_eq!(collected.stats.parse_failures, 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
