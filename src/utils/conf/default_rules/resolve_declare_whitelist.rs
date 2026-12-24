// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/default_rules/resolve_declare_whitelist.rs

//! 数据来自 `assets/symbols/*.symbols`（勿手改），构建期 LZ4 压缩后嵌入，
//! 首次查询时由 LazyLock 懒解压。

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::pwarn;

use super::super::TAG;

static ELF_SYMBOLS_LZ4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/elf.symbols.lz4"));
static MACHO_SYMBOLS_LZ4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/macho.symbols.lz4"));
static COFF_SYMBOLS_LZ4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/coff.symbols.lz4"));

static DECOMPRESS_FAILED_WARNED: AtomicBool = AtomicBool::new(false);

fn decompress(name: &str, bytes: &[u8]) -> Box<[u8]> {
    match lz4_flex::decompress_size_prepended(bytes) {
        Ok(data) => data.into_boxed_slice(),
        Err(err) => {
            if !DECOMPRESS_FAILED_WARNED.swap(true, Ordering::Relaxed) {
                pwarn!(
                    TAG,
                    "{} 白名单 LZ4 解压失败，已降级为空白名单（当前目标分区为空；strict 或未被显式规则放行的 extra 模式下对应符号保持原导入，off 与显式放行的 extra 仍可解析）: {:?}",
                    name,
                    err
                );
            }
            Vec::new().into_boxed_slice()
        }
    }
}

/// ELF 及类 ELF 目标（Linux / BSD / Android）的系统库白名单。
pub(crate) static ELF_SYMBOLS: LazyLock<Box<[u8]>> =
    LazyLock::new(|| decompress("ELF", ELF_SYMBOLS_LZ4));

/// Mach-O 目标（macOS / iOS 等）的系统库白名单。
pub(crate) static MACHO_SYMBOLS: LazyLock<Box<[u8]>> =
    LazyLock::new(|| decompress("Mach-O", MACHO_SYMBOLS_LZ4));

/// COFF 目标（Windows MSVC / MinGW，另含 Cygwin、UEFI 等 PE 目标）的系统库白名单。
pub(crate) static COFF_SYMBOLS: LazyLock<Box<[u8]>> =
    LazyLock::new(|| decompress("COFF", COFF_SYMBOLS_LZ4));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_lz4_degrades_to_empty_whitelist() {
        assert!(decompress("测试", b"not-lz4-data").is_empty());
    }
}
