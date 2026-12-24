// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/symbols/pe.rs

//! PE / COFF 系统库导出符号抓取、修饰名处理与过滤。

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result, bail};
use object::Object;

use super::util::{CollectedSymbols, ScanStats, add_coff_name, finish_collected};

const SYSTEM_SUBDIRS: &[&str] = &["System32", "SysWOW64"];
const PE_EXTENSIONS: &[&str] = &["dll", "drv", "ocx", "cpl"];

pub(crate) fn collect_windows(root: &Path, max_skipped: usize) -> Result<CollectedSymbols> {
    if !root.is_dir() {
        bail!("Windows 根目录不存在: {}", root.display());
    }
    let mut symbols = BTreeSet::new();
    let mut stats = ScanStats::default();
    for subdir in SYSTEM_SUBDIRS {
        let dir = root.join(subdir);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => {
                return Err(err).with_context(|| format!("无法读取目录 {}", dir.display()));
            }
        };
        for entry in entries {
            let entry = entry.with_context(|| format!("读取目录 {} 失败", dir.display()))?;
            let path = entry.path();
            if !path.is_file() || !has_pe_extension(&path) {
                continue;
            }
            add_pe_exports(&path, &mut symbols, &mut stats);
        }
    }
    finish_collected(
        &format!("COFF Windows 根目录 {}", root.display()),
        symbols,
        stats,
        max_skipped,
    )
}

fn has_pe_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            PE_EXTENSIONS
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
        })
}

fn add_pe_exports(path: &Path, symbols: &mut BTreeSet<String>, stats: &mut ScanStats) {
    stats.scanned += 1;
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            stats.skipped += 1;
            return;
        }
        Err(_) => {
            stats.parse_failures += 1;
            return;
        }
    };
    let file = match object::File::parse(&*data) {
        Ok(file) => file,
        Err(_) => {
            stats.parse_failures += 1;
            return;
        }
    };
    let exports = match file.exports() {
        Ok(exports) => exports,
        Err(_) => {
            stats.parse_failures += 1;
            return;
        }
    };
    stats.parsed += 1;
    for export in exports {
        let Ok(export) = export else {
            stats.parse_failures += 1;
            continue;
        };
        let name_or_ordinal = export.name();
        let Some(raw_name) = name_or_ordinal.name() else {
            continue;
        };
        match std::str::from_utf8(raw_name) {
            Ok(name) => add_coff_name(symbols, name),
            Err(_) => stats.skipped_symbols += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbols::util::MAX_SKIPPED_FILES;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "albedollvm_pe_test_{tag}_{}_{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("创建测试目录");
        dir
    }

    #[test]
    fn recognizes_pe_extensions_case_insensitively() {
        assert!(has_pe_extension(Path::new("a.dll")));
        assert!(has_pe_extension(Path::new("a.DLL")));
        assert!(has_pe_extension(Path::new("a.drv")));
        assert!(!has_pe_extension(Path::new("a.txt")));
        assert!(!has_pe_extension(Path::new("dll")));
    }

    #[test]
    fn corrupt_dll_fails_instead_of_silently_skipping() {
        let root = temp_dir("corrupt");
        let system32 = root.join("System32");
        fs::create_dir_all(&system32).expect("创建 System32");
        fs::write(system32.join("bad.dll"), b"not a PE image").expect("写入损坏 DLL");
        let err = collect_windows(&root, MAX_SKIPPED_FILES).expect_err("损坏 DLL 必须报错");
        assert!(
            err.to_string().contains("解析失败"),
            "错误应当报告解析失败统计: {err}"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
