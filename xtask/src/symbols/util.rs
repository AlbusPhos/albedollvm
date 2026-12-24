// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/symbols/util.rs

//! 符号抓取公共工具：扫描配置、跳过数量上限、C ABI 名称过滤与原子写出资产。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, bail, ensure};

/// 单个数据源默认允许跳过的最大文件数；解析失败不受此阈值豁免。
/// 三类数据源共享该默认上限，可由 `cargo xtask symbols fetch --max-skipped-files` 统一覆盖。
pub(crate) const MAX_SKIPPED_FILES: usize = 64;

/// 单个数据源扫描 / 解析统计。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScanStats {
    pub(crate) scanned: usize,
    pub(crate) parsed: usize,
    pub(crate) skipped: usize,
    pub(crate) parse_failures: usize,
    pub(crate) skipped_symbols: usize,
}

impl ScanStats {
    pub(crate) fn merge(&mut self, other: Self) {
        self.scanned += other.scanned;
        self.parsed += other.parsed;
        self.skipped += other.skipped;
        self.parse_failures += other.parse_failures;
        self.skipped_symbols += other.skipped_symbols;
    }

    pub(crate) fn summary(&self) -> String {
        format!(
            "扫描 {}，解析成功 {}，跳过 {}，解析失败 {}，跳过符号 {}",
            self.scanned, self.parsed, self.skipped, self.parse_failures, self.skipped_symbols
        )
    }

    /// 解析失败必须报错；跳过文件超过阈值同样报错，避免产出残缺白名单。
    pub(crate) fn ensure_acceptable(&self, label: &str, max_skipped: usize) -> Result<()> {
        if self.parse_failures > 0 {
            bail!(
                "{label}: {} 个文件解析失败（{}），拒绝产出残缺白名单",
                self.parse_failures,
                self.summary()
            );
        }
        ensure!(
            self.skipped <= max_skipped,
            "{label}: 跳过文件 {} 超过阈值 {}（{}），拒绝产出残缺白名单；确属正常时可调高 --max-skipped-files",
            self.skipped,
            max_skipped,
            self.summary()
        );
        Ok(())
    }
}

/// 采集结果：符号集与扫描统计。
#[derive(Debug)]
pub(crate) struct CollectedSymbols {
    pub(crate) symbols: BTreeSet<String>,
    pub(crate) stats: ScanStats,
}

pub(crate) fn finish_collected(
    label: &str,
    symbols: BTreeSet<String>,
    stats: ScanStats,
    max_skipped: usize,
) -> Result<CollectedSymbols> {
    stats.ensure_acceptable(label, max_skipped)?;
    Ok(CollectedSymbols { symbols, stats })
}

/// 工作区根目录（`xtask` 的父目录）。
pub(crate) fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask 必须位于工作区根目录下")
        .to_path_buf()
}

/// 默认的资产目录。
pub(crate) fn default_symbols_dir() -> PathBuf {
    workspace_root().join("assets/symbols")
}

/// 是否为纯 C 标识符（ASCII）。
pub(crate) fn is_c_ident(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some((first, rest)) = bytes.split_first() else {
        return false;
    };
    (first.is_ascii_alphabetic() || *first == b'_')
        && rest
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

/// COFF 允许的符号形式：C 标识符，或 `_foo@12` / `foo@12` / `@foo@12`。
pub(crate) fn is_coff_symbol(name: &str) -> bool {
    if is_c_ident(name) {
        return true;
    }
    let Some((base, count)) = name.rsplit_once('@') else {
        return false;
    };
    if count.is_empty() || !count.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let base = base
        .strip_prefix('_')
        .or_else(|| base.strip_prefix('@'))
        .unwrap_or(base);
    is_c_ident(base)
}

/// 是否为系统 C ABI 名称（拒绝 Itanium C++ mangling）。
pub(crate) fn is_c_abi_name(name: &str) -> bool {
    is_c_ident(name) && !name.starts_with("_Z") && !name.starts_with("__Z")
}

/// Mach-O 对象符号带一个前导 `_`，运行时使用去掉该前缀的逻辑名。
pub(crate) fn normalize_macho(raw: &str) -> Option<&str> {
    let name = raw.strip_prefix('_').unwrap_or(raw);
    is_c_abi_name(name).then_some(name)
}

pub(crate) fn add_macho_name(set: &mut BTreeSet<String>, raw: &str) {
    if let Some(name) = normalize_macho(raw) {
        set.insert(name.to_owned());
    }
}

/// 同时收录归一化名和 32 位 COFF 修饰名，供 `lookup_name` / `alt_name` 回退。
pub(crate) fn add_coff_name(set: &mut BTreeSet<String>, raw: &str) {
    if is_c_ident(raw) {
        set.insert(raw.to_owned());
        return;
    }
    if let Some((base, _)) = raw.rsplit_once('@') {
        let base = base
            .strip_prefix('_')
            .or_else(|| base.strip_prefix('@'))
            .unwrap_or(base);
        if is_c_ident(base) {
            set.insert(base.to_owned());
        }
    }
    if is_coff_symbol(raw) {
        set.insert(raw.to_owned());
    }
}

/// 读取 deny 列表（每行一个，`#` 注释与空行忽略）。
pub(crate) fn read_list(path: &Path) -> Result<Vec<String>> {
    let text = fs::read_to_string(path).with_context(|| format!("无法读取 {}", path.display()))?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(ToOwned::to_owned)
        .collect())
}

static TEMP_SEQ: AtomicUsize = AtomicUsize::new(0);

/// 原子写入排序后的符号表；内容未变化时返回 `false`。
///
/// 先写同目录临时文件再 rename 覆盖，失败时保留原资产，不预先删除旧文件。
pub(crate) fn write_symbols(path: &Path, symbols: &BTreeSet<String>) -> Result<bool> {
    let mut content = String::with_capacity(symbols.iter().map(|name| name.len() + 1).sum());
    for symbol in symbols {
        content.push_str(symbol);
        content.push('\n');
    }

    if fs::read_to_string(path).ok().as_deref() == Some(content.as_str()) {
        return Ok(false);
    }

    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).with_context(|| format!("无法创建目录 {}", parent.display()))?;
    }

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("符号资产路径缺少有效文件名")?;
    let tmp = path.with_file_name(format!(
        ".{file_name}.tmp.{}.{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    if let Err(err) = fs::write(&tmp, content.as_bytes()) {
        let _ = fs::remove_file(&tmp);
        return Err(err).with_context(|| format!("无法写入临时文件 {}", tmp.display()));
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err).with_context(|| format!("无法原子替换 {}", path.display()));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_c_identifiers() {
        assert!(is_c_ident("malloc"));
        assert!(is_c_ident("_Exit"));
        assert!(!is_c_ident(""));
        assert!(!is_c_ident("9foo"));
        assert!(!is_c_ident("foo@12"));
        assert!(is_c_abi_name("malloc"));
        assert!(!is_c_abi_name("_Z3foov"));
        assert!(!is_c_abi_name("__Z3foov"));
    }

    #[test]
    fn normalizes_macho_names() {
        assert_eq!(normalize_macho("_malloc"), Some("malloc"));
        assert_eq!(normalize_macho("__error"), Some("_error"));
        assert_eq!(normalize_macho("malloc"), Some("malloc"));
        assert_eq!(normalize_macho("_OBJC_CLASS_$_Foo"), None);
    }

    #[test]
    fn accepts_and_rewrites_coff_decorations() {
        assert!(is_coff_symbol("_foo@12"));
        assert!(is_coff_symbol("foo@12"));
        assert!(is_coff_symbol("@foo@8"));
        assert!(!is_coff_symbol("_foo@"));
        assert!(!is_coff_symbol("?foo@@YAXH@Z"));

        let mut symbols = BTreeSet::new();
        add_coff_name(&mut symbols, "_foo@12");
        assert!(symbols.contains("foo"));
        assert!(symbols.contains("_foo@12"));
    }

    #[test]
    fn scan_stats_reject_parse_failures_and_excess_skips() {
        let mut stats = ScanStats {
            scanned: 10,
            parsed: 9,
            skipped: 1,
            parse_failures: 0,
            skipped_symbols: 0,
        };
        assert!(stats.ensure_acceptable("test", MAX_SKIPPED_FILES).is_ok());
        stats.parse_failures = 1;
        assert!(stats.ensure_acceptable("test", MAX_SKIPPED_FILES).is_err());
        stats.parse_failures = 0;
        stats.skipped = MAX_SKIPPED_FILES + 1;
        assert!(stats.ensure_acceptable("test", MAX_SKIPPED_FILES).is_err());
        // 阈值可调：更高的上限接受同样的跳过数。
        assert!(
            stats
                .ensure_acceptable("test", MAX_SKIPPED_FILES + 1)
                .is_ok()
        );
    }

    #[test]
    fn write_symbols_replaces_atomically() {
        let dir = std::env::temp_dir().join(format!(
            "albedollvm_symbols_test_{}_{}",
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("test.symbols");
        let mut first = BTreeSet::new();
        first.insert("alpha".to_owned());
        assert!(write_symbols(&path, &first).expect("first write"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "alpha\n");
        assert!(!write_symbols(&path, &first).expect("unchanged write"));

        let mut second = BTreeSet::new();
        second.insert("beta".to_owned());
        assert!(write_symbols(&path, &second).expect("second write"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "beta\n");
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "临时文件应当被清理或重命名");
        let _ = fs::remove_dir_all(&dir);
    }
}
