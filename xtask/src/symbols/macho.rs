// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/symbols/macho.rs

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use object::Object;
use walkdir::WalkDir;

use super::util::{add_macho_name, normalize_macho};

/// 从 macOS SDK 的 `.tbd` 收集导出符号；默认仅扫 resolver auto-open 目录，
/// `include_frameworks` 为 true 时额外扫描 Frameworks。
pub(crate) fn collect_tbd_dir(root: &Path, include_frameworks: bool) -> Result<BTreeSet<String>> {
    let mut symbols = BTreeSet::new();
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
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        collect_tbd_text(&text, &mut symbols);
    }
    Ok(symbols)
}

/// 直接从 Mach-O 文件收集导出符号（可选，主要供非 SDK 根目录使用）。
pub(crate) fn collect_macho_root(
    root: &Path,
    include_frameworks: bool,
) -> Result<BTreeSet<String>> {
    let mut symbols = BTreeSet::new();
    for dir in [
        root.join("usr/lib"),
        root.join("usr/lib/system"),
        root.join("System/Cryptexes/OS/usr/lib"),
        root.join("Library/Apple/usr/lib"),
    ] {
        collect_dylibs(&dir, &mut symbols);
    }
    if include_frameworks {
        for dir in [
            root.join("System/Library/Frameworks"),
            root.join("System/Library/PrivateFrameworks"),
        ] {
            collect_frameworks(&dir, &mut symbols);
        }
    }
    Ok(symbols)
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

fn collect_dylibs(dir: &Path, symbols: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("dylib") {
            continue;
        }
        add_macho_exports(&path, symbols);
    }
}

fn collect_frameworks(dir: &Path, symbols: &mut BTreeSet<String>) {
    let Ok(frameworks) = fs::read_dir(dir) else {
        return;
    };
    for framework in frameworks.flatten() {
        let version_dir = framework.path().join("Versions/A");
        let Ok(entries) = fs::read_dir(version_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                add_macho_exports(&path, symbols);
            }
        }
    }
}

fn add_macho_exports(path: &Path, symbols: &mut BTreeSet<String>) {
    let Ok(data) = fs::read(path) else {
        return;
    };
    let Ok(file) = object::File::parse(&*data) else {
        return;
    };
    let Ok(exports) = file.exports() else {
        return;
    };
    for export in exports {
        let Ok(export) = export else {
            continue;
        };
        let name_or_ordinal = export.name();
        let Some(raw_name) = name_or_ordinal.name() else {
            continue;
        };
        if let Ok(name) = std::str::from_utf8(raw_name) {
            add_macho_name(symbols, name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
