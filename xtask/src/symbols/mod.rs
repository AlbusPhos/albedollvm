// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/symbols/mod.rs

mod check;
mod elf;
mod macho;
mod pe;
pub(crate) mod util;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand, ValueEnum};

use check::{COFF_FILE, DENY_EXACT_FILE, DENY_PREFIX_FILE, ELF_FILE, MACHO_FILE};
use util::{
    ScanStats, add_coff_name, default_symbols_dir, is_c_abi_name, is_coff_symbol, normalize_macho,
    read_list, write_symbols,
};

#[derive(Debug, Subcommand)]
pub(crate) enum SymbolsCommand {
    /// Fetch system exports and rewrite assets/symbols/*.symbols.
    Fetch(FetchArgs),
    /// Validate the committed symbol assets without touching the network.
    Check(CheckArgs),
    /// One-shot migration helper: extract symbols from the old generated Rust file.
    ImportLegacy(ImportLegacyArgs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Platform {
    Elf,
    Macho,
    Coff,
    All,
}

impl Platform {
    fn file(self) -> &'static str {
        match self {
            Self::Elf => ELF_FILE,
            Self::Macho => MACHO_FILE,
            Self::Coff => COFF_FILE,
            Self::All => unreachable!("All 会被展开"),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Elf => "ELF",
            Self::Macho => "Mach-O",
            Self::Coff => "COFF",
            Self::All => unreachable!("All 会被展开"),
        }
    }
}

#[derive(Debug, Args)]
pub(crate) struct FetchArgs {
    /// 目标平台；默认同时更新三个分区。
    #[arg(long, value_enum, default_value = "all")]
    platform: Platform,
    /// 系统根目录：按 resolver 的 SYSTEM_DIRS 扫描其下的系统库，可重复指定。
    #[arg(long)]
    root: Vec<PathBuf>,
    /// 额外的系统库目录（例如 musl 工具链目录），可重复指定。
    #[arg(long)]
    extra_dir: Vec<PathBuf>,
    /// Android NDK 根目录（bionic 导出）。
    #[arg(long, alias = "android-ndk")]
    ndk_dir: Option<PathBuf>,
    /// Windows 根目录（读取 System32 + SysWOW64）。
    #[arg(long)]
    windows_root: Option<PathBuf>,
    /// macOS SDK 根目录（读取 *.tbd）。
    #[arg(long)]
    macos_sdk: Option<PathBuf>,
    /// macOS 根目录（直接读取 dylib / framework 导出）。
    #[arg(long)]
    macos_root: Option<PathBuf>,
    /// 额外扫描 macOS Frameworks（默认只扫 resolver auto-open 的 usr/lib 目录）。
    #[arg(long)]
    macos_frameworks: bool,
    /// 额外符号文件（每行一个，加入所有平台）。
    #[arg(long)]
    extra_symbols_file: Option<PathBuf>,
    /// 「永不动态解析」精确名单。
    #[arg(long)]
    deny_exact: Option<PathBuf>,
    /// 「永不动态解析」前缀名单。
    #[arg(long)]
    deny_prefixes: Option<PathBuf>,
    /// 输出目录，默认 assets/symbols。
    #[arg(long)]
    out_dir: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub(crate) struct CheckArgs {
    /// 资产目录，默认 assets/symbols。
    #[arg(long)]
    dir: Option<PathBuf>,
    #[arg(long)]
    deny_exact: Option<PathBuf>,
    #[arg(long)]
    deny_prefixes: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub(crate) struct ImportLegacyArgs {
    /// 旧的 resolve_declare_whitelist.rs。
    #[arg(long)]
    from: PathBuf,
    /// 输出目录，默认 assets/symbols。
    #[arg(long)]
    out_dir: Option<PathBuf>,
    #[arg(long)]
    deny_exact: Option<PathBuf>,
    #[arg(long)]
    deny_prefixes: Option<PathBuf>,
}

pub(crate) fn run(command: SymbolsCommand) -> Result<()> {
    match command {
        SymbolsCommand::Fetch(args) => fetch(args),
        SymbolsCommand::Check(args) => check(args),
        SymbolsCommand::ImportLegacy(args) => import_legacy(args),
    }
}

fn fetch(args: FetchArgs) -> Result<()> {
    let out_dir = args.out_dir.clone().unwrap_or_else(default_symbols_dir);
    let (exact, prefixes) = load_deny(args.deny_exact.as_ref(), args.deny_prefixes.as_ref())?;
    let extra = read_extra(args.extra_symbols_file.as_deref())?;

    let platforms: Vec<Platform> = match args.platform {
        Platform::All => vec![Platform::Elf, Platform::Macho, Platform::Coff],
        platform => vec![platform],
    };

    let mut results = Vec::with_capacity(platforms.len());
    for platform in platforms {
        let (mut symbols, stats) = match platform {
            Platform::Elf => fetch_elf(&args)?,
            Platform::Macho => fetch_macho(&args)?,
            Platform::Coff => fetch_coff(&args)?,
            Platform::All => unreachable!("All 已展开"),
        };

        for name in &extra {
            if platform == Platform::Coff {
                add_coff_name(&mut symbols, name);
            } else {
                symbols.insert(name.clone());
            }
        }
        apply_deny(&mut symbols, &exact, &prefixes);

        if platform != Platform::Macho {
            ensure!(
                !symbols.is_empty(),
                "{} 数据源没有产出任何符号",
                platform.label()
            );
        }

        results.push((platform, symbols, stats));
    }

    // 所有平台都抓取成功后再落盘，避免 `--platform all` 留下半套数据。
    for (platform, symbols, stats) in results {
        let path = out_dir.join(platform.file());
        println!("{} 扫描统计: {}", platform.label(), stats.summary());
        let changed = write_symbols(&path, &symbols)?;
        println!(
            "{}: {} 条{}",
            platform.label(),
            symbols.len(),
            if changed {
                "（已更新）"
            } else {
                "（无变化）"
            }
        );
    }
    Ok(())
}

fn check(args: CheckArgs) -> Result<()> {
    let dir = args.dir.unwrap_or_else(default_symbols_dir);
    let (exact_path, prefix_path) =
        deny_paths(args.deny_exact.as_ref(), args.deny_prefixes.as_ref());
    check::check(&dir, &exact_path, &prefix_path)
}

fn import_legacy(args: ImportLegacyArgs) -> Result<()> {
    let out_dir = args.out_dir.unwrap_or_else(default_symbols_dir);
    let (exact, prefixes) = load_deny(args.deny_exact.as_ref(), args.deny_prefixes.as_ref())?;
    let text = fs::read_to_string(&args.from)
        .with_context(|| format!("无法读取 {}", args.from.display()))?;

    let mut results = Vec::with_capacity(3);
    for (static_name, file, label) in [
        ("ELF_WHITELIST", ELF_FILE, "ELF"),
        ("MACHO_WHITELIST", MACHO_FILE, "Mach-O"),
        ("COFF_WHITELIST", COFF_FILE, "COFF"),
    ] {
        let mut symbols = extract_legacy(&text, static_name)?;
        apply_deny(&mut symbols, &exact, &prefixes);
        let mut symbols = normalize_legacy_symbols(file, symbols)?;
        apply_deny(&mut symbols, &exact, &prefixes);
        results.push((label, file, symbols));
    }
    for (label, file, symbols) in results {
        let path = out_dir.join(file);
        let changed = write_symbols(&path, &symbols)?;
        println!(
            "{label}: {} 条{}",
            symbols.len(),
            if changed {
                "（已写入）"
            } else {
                "（无变化）"
            }
        );
    }
    Ok(())
}

fn fetch_elf(args: &FetchArgs) -> Result<(BTreeSet<String>, ScanStats)> {
    let mut symbols = BTreeSet::new();
    let mut stats = ScanStats::default();
    let mut used = false;

    for root in &args.root {
        let collected = elf::collect_system_root(root)?;
        stats.merge(collected.stats);
        let count = merge_source(
            &mut symbols,
            collected.symbols,
            &format!("系统根目录 ({})", root.display()),
        );
        ensure!(
            count > 0,
            "系统根目录 {} 的 resolver 目录没有产出任何 ELF 符号",
            root.display()
        );
        used = true;
    }
    for dir in &args.extra_dir {
        let collected = elf::collect_extra_dir(dir)?;
        stats.merge(collected.stats);
        let count = merge_source(
            &mut symbols,
            collected.symbols,
            &format!("额外库目录 ({})", dir.display()),
        );
        ensure!(
            count > 0,
            "额外库目录 {} 没有产出任何 ELF 符号",
            dir.display()
        );
        used = true;
    }
    if let Some(dir) = &args.ndk_dir {
        let collected = elf::collect_ndk(dir)?;
        stats.merge(collected.stats);
        let count = merge_source(
            &mut symbols,
            collected.symbols,
            &format!("Android NDK ({})", dir.display()),
        );
        ensure!(
            count > 0,
            "Android NDK {} 没有产出任何 ELF 符号",
            dir.display()
        );
        used = true;
    }

    ensure!(
        used,
        "ELF 未指定数据源，请提供 --root / --extra-dir / --ndk-dir"
    );
    Ok((symbols, stats))
}

fn fetch_macho(args: &FetchArgs) -> Result<(BTreeSet<String>, ScanStats)> {
    let mut symbols = BTreeSet::new();
    let mut stats = ScanStats::default();
    let mut used = false;

    if let Some(dir) = &args.macos_sdk {
        ensure!(dir.is_dir(), "macOS SDK 目录不存在: {}", dir.display());
        let collected = macho::collect_tbd_dir(dir, args.macos_frameworks)?;
        stats.merge(collected.stats);
        let count = merge_source(
            &mut symbols,
            collected.symbols,
            &format!("macOS SDK ({})", dir.display()),
        );
        ensure!(
            count > 0,
            "macOS SDK {} 的 resolver 目录没有产出任何符号",
            dir.display()
        );
        used = true;
    }
    if let Some(dir) = &args.macos_root {
        ensure!(dir.is_dir(), "macOS 根目录不存在: {}", dir.display());
        let collected = macho::collect_macho_root(dir, args.macos_frameworks)?;
        stats.merge(collected.stats);
        let count = merge_source(
            &mut symbols,
            collected.symbols,
            &format!("macOS root ({})", dir.display()),
        );
        ensure!(
            count > 0,
            "macOS 根目录 {} 的 resolver 目录没有产出任何符号",
            dir.display()
        );
        used = true;
    }

    ensure!(
        used,
        "Mach-O 未指定数据源，请提供 --macos-sdk 或 --macos-root（需在 macOS 上运行）"
    );
    ensure!(!symbols.is_empty(), "Mach-O 数据源没有产出任何符号");
    Ok((symbols, stats))
}

fn fetch_coff(args: &FetchArgs) -> Result<(BTreeSet<String>, ScanStats)> {
    let root = args
        .windows_root
        .as_ref()
        .context("COFF 未指定数据源，请提供 --windows-root")?;
    ensure!(root.is_dir(), "Windows 根目录不存在: {}", root.display());
    let mut symbols = BTreeSet::new();
    let collected = pe::collect_windows(root)?;
    let stats = collected.stats;
    merge_source(
        &mut symbols,
        collected.symbols,
        &format!("Windows System32+SysWOW64 ({})", root.display()),
    );
    ensure!(!symbols.is_empty(), "COFF 数据源没有产出任何符号");
    Ok((symbols, stats))
}

fn read_extra(path: Option<&std::path::Path>) -> Result<BTreeSet<String>> {
    let Some(path) = path else {
        return Ok(BTreeSet::new());
    };
    let text = fs::read_to_string(path)
        .with_context(|| format!("无法读取额外符号文件 {}", path.display()))?;
    let mut symbols = BTreeSet::new();
    for line in text.lines() {
        let name = line.trim();
        if name.is_empty() || name.starts_with('#') {
            continue;
        }
        ensure!(
            is_c_abi_name(name),
            "{} 包含非法 C ABI 标识符: {:?}",
            path.display(),
            name
        );
        symbols.insert(name.to_owned());
    }
    Ok(symbols)
}

fn merge_source(symbols: &mut BTreeSet<String>, source: BTreeSet<String>, label: &str) -> usize {
    let source_len = source.len();
    let before = symbols.len();
    symbols.extend(source);
    println!(
        "  {label}: {source_len} 个符号（合并新增 {}）",
        symbols.len() - before
    );
    source_len
}

fn apply_deny(symbols: &mut BTreeSet<String>, exact: &BTreeSet<String>, prefixes: &[String]) {
    symbols.retain(|name| {
        !exact.contains(name) && !prefixes.iter().any(|prefix| name.starts_with(prefix))
    });
}

fn deny_paths(exact: Option<&PathBuf>, prefixes: Option<&PathBuf>) -> (PathBuf, PathBuf) {
    let defaults = default_symbols_dir();
    (
        exact
            .cloned()
            .unwrap_or_else(|| defaults.join(DENY_EXACT_FILE)),
        prefixes
            .cloned()
            .unwrap_or_else(|| defaults.join(DENY_PREFIX_FILE)),
    )
}

fn load_deny(
    exact: Option<&PathBuf>,
    prefixes: Option<&PathBuf>,
) -> Result<(BTreeSet<String>, Vec<String>)> {
    let (exact_path, prefix_path) = deny_paths(exact, prefixes);
    let exact = read_list(&exact_path)?.into_iter().collect();
    let prefixes = read_list(&prefix_path)?;
    Ok((exact, prefixes))
}

fn normalize_legacy_symbols(file: &str, symbols: BTreeSet<String>) -> Result<BTreeSet<String>> {
    let mut normalized = BTreeSet::new();
    match file {
        COFF_FILE => {
            for name in symbols {
                ensure!(is_coff_symbol(&name), "{file} 包含非法 COFF 符号: {name:?}");
                add_coff_name(&mut normalized, &name);
            }
        }
        MACHO_FILE => {
            for name in symbols {
                let logical = normalize_macho(&name)
                    .with_context(|| format!("{file} 包含非法 Mach-O 符号: {name:?}"))?;
                normalized.insert(logical.to_owned());
            }
        }
        _ => {
            for name in symbols {
                ensure!(is_c_abi_name(&name), "{file} 包含非法 C ABI 符号: {name:?}");
                normalized.insert(name);
            }
        }
    }
    Ok(normalized)
}

fn extract_legacy(text: &str, static_name: &str) -> Result<BTreeSet<String>> {
    let marker = format!("pub static {static_name}");
    let start = text
        .find(&marker)
        .with_context(|| format!("找不到 {static_name}"))?;
    let rest = &text[start..];
    let assignment = rest
        .find("= &[")
        .with_context(|| format!("{static_name} 缺少 `= &[`"))?
        + 4;
    let rest = &rest[assignment..];
    let end = rest
        .find("];")
        .with_context(|| format!("{static_name} 缺少结尾 `];`"))?;
    let body = &rest[..end];

    let mut symbols = BTreeSet::new();
    for (index, part) in body.split('"').enumerate() {
        if index % 2 == 1 && !part.is_empty() {
            symbols.insert(part.to_owned());
        }
    }
    Ok(symbols)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_legacy_symbol_arrays() {
        let text = r#"
pub static ELF_WHITELIST: &[&str] = &[
    "malloc",
    "free",
];
pub static MACHO_WHITELIST: &[&str] = &[];
"#;

        let elf = extract_legacy(text, "ELF_WHITELIST").unwrap();
        assert_eq!(
            elf.into_iter().collect::<Vec<_>>(),
            vec!["free".to_owned(), "malloc".to_owned()]
        );
        assert!(extract_legacy(text, "MACHO_WHITELIST").unwrap().is_empty());
    }

    #[test]
    fn normalizes_and_validates_legacy_symbols() {
        let mut elf_raw = BTreeSet::new();
        elf_raw.insert("malloc".to_owned());
        let elf = normalize_legacy_symbols(ELF_FILE, elf_raw).unwrap();
        assert!(elf.contains("malloc"));

        let mut bad_elf = BTreeSet::new();
        bad_elf.insert("_Z3foov".to_owned());
        assert!(normalize_legacy_symbols(ELF_FILE, bad_elf).is_err());

        let mut coff_raw = BTreeSet::new();
        coff_raw.insert("_foo@12".to_owned());
        let coff = normalize_legacy_symbols(COFF_FILE, coff_raw).unwrap();
        assert!(coff.contains("foo"));
        assert!(coff.contains("_foo@12"));

        let mut bad_coff = BTreeSet::new();
        bad_coff.insert("?foo@@YAXH@Z".to_owned());
        assert!(normalize_legacy_symbols(COFF_FILE, bad_coff).is_err());

        let mut macho_raw = BTreeSet::new();
        macho_raw.insert("_malloc".to_owned());
        let macho = normalize_legacy_symbols(MACHO_FILE, macho_raw).unwrap();
        assert!(macho.contains("malloc"));
        assert!(!macho.contains("_malloc"));
    }
}
