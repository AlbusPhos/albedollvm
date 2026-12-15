// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/symbols/check.rs

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

use super::util::{is_c_abi_name, is_coff_symbol, read_list};

pub(crate) const ELF_FILE: &str = "elf.symbols";
pub(crate) const MACHO_FILE: &str = "macho.symbols";
pub(crate) const COFF_FILE: &str = "coff.symbols";
pub(crate) const DENY_EXACT_FILE: &str = "deny-exact.txt";
pub(crate) const DENY_PREFIX_FILE: &str = "deny-prefixes.txt";

struct Asset {
    label: &'static str,
    file: &'static str,
    validate: fn(&str) -> bool,
    min_count: usize,
    allow_empty: bool,
}

const ASSETS: &[Asset] = &[
    Asset {
        label: "ELF",
        file: ELF_FILE,
        validate: is_c_abi_name,
        min_count: 5_000,
        allow_empty: false,
    },
    Asset {
        label: "Mach-O",
        file: MACHO_FILE,
        validate: is_c_abi_name,
        min_count: 0,
        allow_empty: true,
    },
    Asset {
        label: "COFF",
        file: COFF_FILE,
        validate: is_coff_symbol,
        min_count: 10_000,
        allow_empty: false,
    },
];

pub(crate) fn check(dir: &Path, deny_exact: &Path, deny_prefixes: &Path) -> Result<()> {
    let exact: BTreeSet<String> = read_list(deny_exact)?.into_iter().collect();
    let prefixes = read_list(deny_prefixes)?;
    let mut total = 0;

    for asset in ASSETS {
        let path = dir.join(asset.file);
        let text = fs::read_to_string(&path)
            .with_context(|| format!("无法读取符号资产 {}", path.display()))?;
        ensure!(text.is_ascii(), "{} 必须是纯 ASCII", path.display());
        ensure!(
            !text.contains('\r'),
            "{} 必须使用 LF 换行，不能包含 CR",
            path.display()
        );
        if !text.is_empty() {
            ensure!(
                text.ends_with('\n'),
                "{} 末尾必须有一个换行符",
                path.display()
            );
        }

        let lines: Vec<&str> = text.lines().collect();
        if lines.is_empty() {
            if asset.allow_empty {
                eprintln!(
                    "warning: {} 当前为空；首次 CI 更新后应补全 Mach-O 符号",
                    path.display()
                );
            } else {
                bail!("{} 不能为空", path.display());
            }
        }
        ensure!(
            lines.len() >= asset.min_count,
            "{} 只有 {} 条符号，低于最低要求 {}；请重新运行 cargo xtask symbols fetch",
            path.display(),
            lines.len(),
            asset.min_count
        );

        for (index, line) in lines.iter().enumerate() {
            ensure!(
                !line.is_empty(),
                "{}:{} 包含空行",
                path.display(),
                index + 1
            );
            ensure!(
                (asset.validate)(line),
                "{}:{} 不是合法的 {} 符号: {:?}",
                path.display(),
                index + 1,
                asset.label,
                line
            );
            ensure!(
                !exact.contains(*line),
                "{}:{} 包含应被剔除的符号 {:?}",
                path.display(),
                index + 1,
                line
            );
            for prefix in &prefixes {
                ensure!(
                    !line.starts_with(prefix),
                    "{}:{} 命中应被剔除的前缀 {:?}: {:?}",
                    path.display(),
                    index + 1,
                    prefix,
                    line
                );
            }
        }

        for pair in lines.windows(2) {
            ensure!(
                pair[0] < pair[1],
                "{} 必须严格递增（排序且无重复）: {:?} vs {:?}",
                path.display(),
                pair[0],
                pair[1]
            );
        }

        total += lines.len();
        println!("{}: {} 条", asset.label, lines.len());
    }

    println!("符号资产校验通过，共 {total} 条。");
    Ok(())
}
