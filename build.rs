// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// build.rs

//! 校验并压缩 `assets/symbols/*.symbols` 到 `OUT_DIR` 供运行期嵌入，同时输出
//! LLVM 前缀 / rpath 与 WSL2 cfg 的构建期配置。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const SYMBOL_DIR: &str = "assets/symbols";
const DENY_EXACT_FILE: &str = "deny-exact.txt";
const DENY_PREFIX_FILE: &str = "deny-prefixes.txt";
const MIN_ELF_SYMBOLS: usize = 5_000;
const MIN_MACHO_SYMBOLS: usize = 5_000;
const MIN_COFF_SYMBOLS: usize = 10_000;

#[derive(Clone, Copy)]
enum SymbolKind {
    CAbi,
    Coff,
}

struct Asset {
    name: &'static str,
    file: &'static str,
    kind: SymbolKind,
    min_count: usize,
    allow_empty: bool,
}

const ASSETS: &[Asset] = &[
    Asset {
        name: "elf",
        file: "elf.symbols",
        kind: SymbolKind::CAbi,
        min_count: MIN_ELF_SYMBOLS,
        allow_empty: false,
    },
    Asset {
        name: "macho",
        file: "macho.symbols",
        kind: SymbolKind::CAbi,
        min_count: MIN_MACHO_SYMBOLS,
        allow_empty: false,
    },
    Asset {
        name: "coff",
        file: "coff.symbols",
        kind: SymbolKind::Coff,
        min_count: MIN_COFF_SYMBOLS,
        allow_empty: false,
    },
];

const LLVM_PREFIX_ENVS: &[(&str, &str)] = &[
    ("CARGO_FEATURE_LLVM21", "LLVM_SYS_211_PREFIX"),
    ("CARGO_FEATURE_LLVM21_LINK", "LLVM_SYS_211_PREFIX"),
    ("CARGO_FEATURE_LLVM22", "LLVM_SYS_221_PREFIX"),
    ("CARGO_FEATURE_LLVM22_LINK", "LLVM_SYS_221_PREFIX"),
    ("CARGO_FEATURE_LLVM23", "LLVM_SYS_231_PREFIX"),
    ("CARGO_FEATURE_LLVM23_LINK", "LLVM_SYS_231_PREFIX"),
];

fn main() {
    // WSL2 CI 用显式 cfg 区分“普通 Linux”与“WSL2”，便于平台门控测试。
    println!("cargo:rustc-check-cfg=cfg(albedollvm_wsl2)");
    println!("cargo:rerun-if-env-changed=OLLVM_TEST_WSL2");
    if env::var_os("OLLVM_TEST_WSL2").is_some() {
        println!("cargo:rustc-cfg=albedollvm_wsl2");
    }

    add_llvm_rpath();
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR 未设置"));

    let symbol_dir = Path::new(SYMBOL_DIR);
    println!("cargo:rerun-if-changed={SYMBOL_DIR}/{DENY_EXACT_FILE}");
    println!("cargo:rerun-if-changed={SYMBOL_DIR}/{DENY_PREFIX_FILE}");
    let deny_exact = read_list(&symbol_dir.join(DENY_EXACT_FILE));
    let deny_prefixes = read_list(&symbol_dir.join(DENY_PREFIX_FILE));

    for asset in ASSETS {
        println!("cargo:rerun-if-changed={SYMBOL_DIR}/{}", asset.file);

        let path = symbol_dir.join(asset.file);
        let bytes =
            fs::read(&path).unwrap_or_else(|err| panic!("读取 {} 失败: {err}", path.display()));
        validate(&bytes, &path, asset, &deny_exact, &deny_prefixes);

        let compressed = lz4_flex::compress_prepend_size(&bytes);
        let out = out_dir.join(format!("{}.symbols.lz4", asset.name));
        fs::write(&out, compressed)
            .unwrap_or_else(|err| panic!("写入 {} 失败: {err}", out.display()));
    }
}

/// 按启用的 `llvm*` Cargo 特性选择对应的 `LLVM_SYS_*_PREFIX` 环境变量。
///
/// 未启用任何 `llvm*` 特性时返回 `None`；同时启用指向不同 LLVM 主版本的特性时 panic。
fn selected_llvm_prefix_env() -> Option<&'static str> {
    let mut selected: Option<&'static str> = None;
    for &(feature_env, prefix_env) in LLVM_PREFIX_ENVS {
        if env::var_os(feature_env).is_some() {
            match selected {
                Some(previous) if previous != prefix_env => {
                    panic!(
                        "不能同时启用指向不同 LLVM 主版本的 llvm* Cargo 特性（同时启用了 {previous} 与 {prefix_env} 对应特性）"
                    );
                }
                _ => selected = Some(prefix_env),
            }
        }
    }
    selected
}

/// 在 macOS 上给插件写入 LLVM rpath，避免全局 DYLD_LIBRARY_PATH 干扰宿主 rustc。
fn add_llvm_rpath() {
    let Some(prefix_env) = selected_llvm_prefix_env() else {
        return;
    };
    println!("cargo:rerun-if-env-changed={prefix_env}");
    if !cfg!(target_os = "macos") {
        return;
    }
    let Some(prefix) = env::var_os(prefix_env) else {
        return;
    };
    if prefix.as_os_str().is_empty() {
        return;
    }
    let lib = PathBuf::from(prefix).join("lib");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
}

fn read_list(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("读取 {} 失败: {err}", path.display()));
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(ToOwned::to_owned)
        .collect()
}

fn validate(
    bytes: &[u8],
    path: &Path,
    asset: &Asset,
    deny_exact: &[String],
    deny_prefixes: &[String],
) {
    let display = path.display();
    assert!(bytes.is_ascii(), "{display} 必须是纯 ASCII");
    assert!(
        !bytes.contains(&b'\r'),
        "{display} 必须使用 LF 换行，不能包含 CR"
    );

    if bytes.is_empty() {
        assert!(asset.allow_empty, "{display} 不能为空");
    } else {
        assert!(bytes.ends_with(b"\n"), "{display} 末尾必须有一个换行符");
    }

    let text = std::str::from_utf8(bytes).expect("已确认纯 ASCII");
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        assert!(asset.allow_empty, "{display} 不能为空");
    }
    assert!(
        lines.len() >= asset.min_count,
        "{display} 只有 {} 条符号，低于最低要求 {}；请重新运行 cargo xtask symbols fetch",
        lines.len(),
        asset.min_count
    );

    let mut previous: Option<&str> = None;
    for (index, &line) in lines.iter().enumerate() {
        assert!(!line.is_empty(), "{display}:{} 包含空行", index + 1);
        assert!(
            validate_symbol(asset.kind, line),
            "{display}:{} 不是合法的 {} 符号: {line:?}",
            index + 1,
            asset.name
        );
        assert!(
            !deny_exact.iter().any(|denied| denied.as_str() == line),
            "{display}:{} 包含应被剔除的符号 {line:?}",
            index + 1
        );
        for prefix in deny_prefixes {
            assert!(
                !line.starts_with(prefix.as_str()),
                "{display}:{} 命中应被剔除的前缀 {prefix:?}: {line:?}",
                index + 1
            );
        }
        if let Some(previous) = previous {
            assert!(
                previous < line,
                "{display} 必须严格递增（排序且无重复）: {previous:?} vs {line:?}"
            );
        }
        previous = Some(line);
    }
}

fn validate_symbol(kind: SymbolKind, name: &str) -> bool {
    match kind {
        SymbolKind::CAbi => is_c_abi_name(name),
        SymbolKind::Coff => is_coff_symbol(name),
    }
}

fn is_c_ident(name: &str) -> bool {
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
fn is_coff_symbol(name: &str) -> bool {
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

/// 系统 C ABI 名称（拒绝 Itanium C++ mangling）。
fn is_c_abi_name(name: &str) -> bool {
    is_c_ident(name) && !name.starts_with("_Z") && !name.starts_with("__Z")
}
