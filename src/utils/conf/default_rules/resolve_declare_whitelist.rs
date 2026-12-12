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

/// ELF 目标（Linux / Android）的系统库白名单。
pub(crate) static ELF_SYMBOLS: &str = include_str!("../../../../assets/symbols/elf.symbols");

/// Mach-O 目标（macOS）的系统库白名单。
pub(crate) static MACHO_SYMBOLS: &str = include_str!("../../../../assets/symbols/macho.symbols");

/// COFF 目标（Windows MSVC / MinGW）的系统库白名单。
pub(crate) static COFF_SYMBOLS: &str = include_str!("../../../../assets/symbols/coff.symbols");
