// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/default_rules/resolve_declare_whitelist.rs

//
// 白名单数据位于 `assets/symbols/*.symbols`，由 `cargo xtask symbols fetch`
// 生成/更新，CI 在 `.github/workflows/symbols.yml` 中定期提交。**不要手工编辑资产**。
//
// build.rs 在构建期用 LZ4 压缩到 OUT_DIR；这里用 include_bytes! 嵌入压缩数据，
// 首次查询时通过 LazyLock 懒解压。运行时在解压后的字节上做行二分。

use std::sync::LazyLock;

static ELF_SYMBOLS_LZ4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/elf.symbols.lz4"));
static MACHO_SYMBOLS_LZ4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/macho.symbols.lz4"));
static COFF_SYMBOLS_LZ4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/coff.symbols.lz4"));

fn decompress(name: &str, bytes: &[u8]) -> Box<[u8]> {
    lz4_flex::decompress_size_prepended(bytes)
        .unwrap_or_else(|err| panic!("{name} 白名单 LZ4 解压失败: {err:?}"))
        .into_boxed_slice()
}

/// ELF 目标（Linux / Android）的系统库白名单。
pub(crate) static ELF_SYMBOLS: LazyLock<Box<[u8]>> =
    LazyLock::new(|| decompress("ELF", ELF_SYMBOLS_LZ4));

/// Mach-O 目标（macOS）的系统库白名单。
pub(crate) static MACHO_SYMBOLS: LazyLock<Box<[u8]>> =
    LazyLock::new(|| decompress("Mach-O", MACHO_SYMBOLS_LZ4));

/// COFF 目标（Windows MSVC / MinGW）的系统库白名单。
pub(crate) static COFF_SYMBOLS: LazyLock<Box<[u8]>> =
    LazyLock::new(|| decompress("COFF", COFF_SYMBOLS_LZ4));
