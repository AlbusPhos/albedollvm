// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/symbols/macho.rs

//! Mach-O 系统库导出符号抓取、名称归一与过滤。

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result, bail};
use object::Object;
use walkdir::WalkDir;

use super::util::{CollectedSymbols, ScanStats, add_macho_name, finish_collected, normalize_macho};

/// 从 macOS SDK 的 `.tbd` 收集导出符号；默认仅扫 resolver auto-open 目录，
/// `include_frameworks` 为 true 时额外扫描 Frameworks。
pub(crate) fn collect_tbd_dir(
    root: &Path,
    include_frameworks: bool,
    max_skipped: usize,
) -> Result<CollectedSymbols> {
    let mut symbols = BTreeSet::new();
    let mut stats = ScanStats::default();
    for entry in WalkDir::new(root).follow_links(false) {
        let entry = entry.with_context(|| format!("遍历 macOS SDK 失败: {}", root.display()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("tbd") {
            continue;
        }
        if !in_resolver_scope(root, path, include_frameworks) {
            continue;
        }
        stats.scanned += 1;
        match fs::read_to_string(path) {
            Ok(text) => {
                stats.parsed += 1;
                collect_tbd_text(&text, &mut symbols);
            }
            Err(err) if err.kind() == ErrorKind::NotFound => stats.skipped += 1,
            Err(_) => stats.parse_failures += 1,
        }
    }
    finish_collected(
        &format!("Mach-O SDK {}", root.display()),
        symbols,
        stats,
        max_skipped,
    )
}

/// 直接从 Mach-O 文件收集导出符号（可选，主要供非 SDK 根目录使用）。
pub(crate) fn collect_macho_root(
    root: &Path,
    include_frameworks: bool,
    max_skipped: usize,
) -> Result<CollectedSymbols> {
    if !root.is_dir() {
        bail!("macOS 根目录不存在: {}", root.display());
    }
    let mut symbols = BTreeSet::new();
    let mut stats = ScanStats::default();
    for dir in [
        root.join("usr/lib"),
        root.join("usr/lib/system"),
        root.join("System/Cryptexes/OS/usr/lib"),
        root.join("Library/Apple/usr/lib"),
    ] {
        collect_dylibs(&dir, &mut symbols, &mut stats)?;
    }
    if include_frameworks {
        for dir in [
            root.join("System/Library/Frameworks"),
            root.join("System/Library/PrivateFrameworks"),
        ] {
            collect_frameworks(&dir, &mut symbols, &mut stats)?;
        }
    }
    finish_collected(
        &format!("Mach-O 根目录 {}", root.display()),
        symbols,
        stats,
        max_skipped,
    )
}

fn in_resolver_scope(root: &Path, path: &Path, include_frameworks: bool) -> bool {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let relative = relative.to_string_lossy().replace('\\', "/");
    let Some((parent, _)) = relative.rsplit_once('/') else {
        return false;
    };
    if matches!(
        parent,
        "usr/lib" | "usr/lib/system" | "System/Cryptexes/OS/usr/lib" | "Library/Apple/usr/lib"
    ) {
        return true;
    }
    include_frameworks
        && (parent.starts_with("System/Library/Frameworks/")
            || parent.starts_with("System/Library/PrivateFrameworks/"))
}

/// 只收集 `exports:` 下的 `symbols` / `weak-def-symbols`，跳过 TLS 与 objc 条目。
pub(crate) fn collect_tbd_text(text: &str, symbols: &mut BTreeSet<String>) {
    let mut in_exports = false;
    let mut symbol_key_indent = None;
    for raw in text.lines() {
        let trimmed = raw.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with("---") {
            in_exports = false;
            symbol_key_indent = None;
            continue;
        }
        let indent = raw.len() - trimmed.len();
        if indent == 0 && !trimmed.starts_with('-') {
            in_exports = trimmed.starts_with("exports:");
            symbol_key_indent = None;
            continue;
        }
        if !in_exports {
            continue;
        }

        if let Some(key_indent) = symbol_key_indent {
            if indent > key_indent {
                collect_tbd_tokens(raw, symbols);
                continue;
            }
            symbol_key_indent = None;
        }

        let Some((key, rest)) = trimmed.split_once(':') else {
            continue;
        };
        if matches!(key.trim(), "symbols" | "weak-def-symbols") {
            collect_tbd_tokens(rest, symbols);
            symbol_key_indent = Some(indent);
        } else {
            // thread-local-symbols / objc-classes / objc-ivars / targets / ...
            symbol_key_indent = None;
        }
    }
}

fn collect_tbd_tokens(text: &str, symbols: &mut BTreeSet<String>) {
    for token in
        text.split(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$' | '@' | '.')))
    {
        if let Some(name) = normalize_macho(token) {
            symbols.insert(name.to_owned());
        }
    }
}

fn read_dir_optional(dir: &Path) -> Result<Option<fs::ReadDir>> {
    match fs::read_dir(dir) {
        Ok(entries) => Ok(Some(entries)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("无法读取目录 {}", dir.display())),
    }
}

fn collect_dylibs(dir: &Path, symbols: &mut BTreeSet<String>, stats: &mut ScanStats) -> Result<()> {
    let Some(entries) = read_dir_optional(dir)? else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry.with_context(|| format!("读取目录 {} 失败", dir.display()))?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("dylib") {
            continue;
        }
        add_macho_exports(&path, symbols, stats);
    }
    Ok(())
}

fn collect_frameworks(
    dir: &Path,
    symbols: &mut BTreeSet<String>,
    stats: &mut ScanStats,
) -> Result<()> {
    let Some(frameworks) = read_dir_optional(dir)? else {
        return Ok(());
    };
    for framework in frameworks {
        let framework = framework.with_context(|| format!("读取目录 {} 失败", dir.display()))?;
        let version_dir = framework.path().join("Versions/A");
        let Some(entries) = read_dir_optional(&version_dir)? else {
            continue;
        };
        for entry in entries {
            let entry =
                entry.with_context(|| format!("读取目录 {} 失败", version_dir.display()))?;
            let path = entry.path();
            if path.is_file() {
                add_macho_exports(&path, symbols, stats);
            }
        }
    }
    Ok(())
}

fn add_macho_exports(path: &Path, symbols: &mut BTreeSet<String>, stats: &mut ScanStats) {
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
            Ok(name) => add_macho_name(symbols, name),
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
            "albedollvm_macho_test_{tag}_{}_{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("创建测试目录");
        dir
    }

    #[test]
    fn parses_inline_and_block_symbol_lists() {
        let text = r#"
--- !tapi-tbd
tbd-version: 4
install-name: '/usr/lib/libSystem.B.dylib'
exports:
  - targets: [ arm64-macos ]
    symbols: [ _malloc, _free, __Z3foov, _OBJC_CLASS_$_Foo ]
    weak-def-symbols:
      - _weak_fn
    thread-local-symbols: [ _tls_only ]
undefineds: [ _not_exported ]
reexported-libraries:
  - libraries: [ '/usr/lib/libfoo.dylib' ]
"#;
        let mut symbols = BTreeSet::new();
        collect_tbd_text(text, &mut symbols);

        assert!(symbols.contains("malloc"));
        assert!(symbols.contains("free"));
        assert!(!symbols.contains("_Z3foov"));
        assert!(symbols.contains("weak_fn"));
        assert!(!symbols.contains("tls_only"));
        assert!(!symbols.contains("not_exported"));
        assert!(!symbols.iter().any(|name| name.contains('$')));
        assert!(!symbols.iter().any(|name| name.starts_with('/')));
    }

    #[test]
    fn unreadable_tbd_fails_instead_of_silently_skipping() {
        let root = temp_dir("bad_tbd");
        let lib_dir = root.join("usr/lib");
        fs::create_dir_all(&lib_dir).expect("创建 SDK 目录");
        fs::write(lib_dir.join("libbad.tbd"), [0xff, 0xfe, 0xfd]).expect("写入无效 UTF-8");
        let err = collect_tbd_dir(&root, false, MAX_SKIPPED_FILES).expect_err("损坏 .tbd 必须报错");
        assert!(
            err.to_string().contains("解析失败"),
            "错误应当报告解析失败统计: {err}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_dylib_fails_instead_of_silently_skipping() {
        let root = temp_dir("bad_dylib");
        let lib_dir = root.join("usr/lib");
        fs::create_dir_all(&lib_dir).expect("创建根目录");
        fs::write(lib_dir.join("libbad.dylib"), b"not macho").expect("写入损坏 dylib");
        let err =
            collect_macho_root(&root, false, MAX_SKIPPED_FILES).expect_err("损坏 dylib 必须报错");
        assert!(
            err.to_string().contains("解析失败"),
            "错误应当报告解析失败统计: {err}"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
