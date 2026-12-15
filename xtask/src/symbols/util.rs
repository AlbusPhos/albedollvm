// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/symbols/util.rs

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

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

/// 是否为系统 C ABI 名称：拒绝 Itanium C++ mangling（`_Z...` / `__Z...`）。
///
/// 与 `resolve_declare` 的“Mangled 声明保持原导入”策略一致；其余名字
/// （包括合法的 `_Rename` 等 C 标识符）保持原样。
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

/// 原子写入排序后的符号表；内容未变化时返回 `false`。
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

    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content.as_bytes())
        .with_context(|| format!("无法写入临时文件 {}", tmp.display()))?;
    if path.exists() {
        fs::remove_file(path).with_context(|| format!("无法替换旧文件 {}", path.display()))?;
    }
    fs::rename(&tmp, path).with_context(|| format!("无法重命名到 {}", path.display()))?;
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
}
