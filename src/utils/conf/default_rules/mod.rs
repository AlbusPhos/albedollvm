// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/default_rules/mod.rs

//! 内置系统库白名单：资产位于 `assets/symbols/*.symbols`，构建期 LZ4 压缩嵌入，
//! 运行时由 `LazyLock` 懒解压，查找为零分配字节行二分。资产由
//! `cargo xtask symbols fetch` 生成，`check` 校验。
//! `deny-exact.txt` / `deny-prefixes.txt` 同时供运行期硬拒绝，优先于白名单命中。

pub mod resolve_declare_whitelist;

use std::cmp::Ordering;
use std::sync::LazyLock;

use memchr::{memchr, memrchr};
use resolve_declare_whitelist::{COFF_SYMBOLS, ELF_SYMBOLS, MACHO_SYMBOLS};

use super::target_func::SymbolTarget;

/// 在按行严格递增的字节串中二分查找；格式由 build.rs 与 xtask 保证。
#[inline]
fn contains_sorted_line(blob: &[u8], needle: &[u8]) -> bool {
    if blob.is_empty() || needle.is_empty() {
        return false;
    }

    let (mut lo, mut hi) = (0usize, blob.len());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let start = memrchr(b'\n', &blob[..mid]).map_or(0, |index| index + 1);
        let end = memchr(b'\n', &blob[mid..]).map_or(blob.len(), |index| mid + index);
        let line = &blob[start..end];

        match line.cmp(needle) {
            Ordering::Equal => return true,
            Ordering::Less => lo = (end + 1).min(blob.len()),
            Ordering::Greater => {
                if start == 0 {
                    return false;
                }
                hi = start - 1;
            }
        }
    }
    false
}

const DENY_EXACT_TEXT: &str = include_str!("../../../../assets/symbols/deny-exact.txt");
const DENY_PREFIX_TEXT: &str = include_str!("../../../../assets/symbols/deny-prefixes.txt");

fn deny_entries(text: &'static str) -> Vec<&'static str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

static DENY_EXACT: LazyLock<Vec<&'static str>> = LazyLock::new(|| deny_entries(DENY_EXACT_TEXT));
static DENY_PREFIXES: LazyLock<Vec<&'static str>> =
    LazyLock::new(|| deny_entries(DENY_PREFIX_TEXT));

/// 符号是否被永久拒绝：精确名或前缀命中 `deny-exact.txt` / `deny-prefixes.txt`。
///
/// 这些符号由链接单元、CRT 或加载器提供，运行期无法 `dlsym`。调用方须让该结果
/// 优先于白名单命中、`whitelist = "off"` 与 `extra` 显式规则。
#[inline]
pub fn is_denied(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    DENY_EXACT.contains(&name)
        || DENY_PREFIXES
            .iter()
            .any(|prefix| !prefix.is_empty() && name.starts_with(prefix))
}

/// 符号是否位于目标平台的系统库白名单中。
#[inline]
pub fn is_whitelisted(name: &str, target: SymbolTarget) -> bool {
    let needle = name.as_bytes();
    if needle.is_empty() {
        return false;
    }

    match target {
        SymbolTarget::Elf => contains_sorted_line(&ELF_SYMBOLS, needle),
        SymbolTarget::MachO => contains_sorted_line(&MACHO_SYMBOLS, needle),
        SymbolTarget::Coff | SymbolTarget::CoffX86 => contains_sorted_line(&COFF_SYMBOLS, needle),
        // WebAssembly 没有系统动态库解析概念，不借用其他平台的白名单。
        SymbolTarget::Wasm => false,
        // 未知目标保守地查询全部分区。
        SymbolTarget::Unknown => {
            contains_sorted_line(&ELF_SYMBOLS, needle)
                || contains_sorted_line(&MACHO_SYMBOLS, needle)
                || contains_sorted_line(&COFF_SYMBOLS, needle)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ELF: SymbolTarget = SymbolTarget::Elf;
    const COFF: SymbolTarget = SymbolTarget::Coff;

    #[test]
    fn contains_sorted_line_handles_edges() {
        let blob = b"alpha\nbeta\ndelta\n";
        assert!(contains_sorted_line(blob, b"alpha"));
        assert!(contains_sorted_line(blob, b"beta"));
        assert!(contains_sorted_line(blob, b"delta"));
        assert!(!contains_sorted_line(blob, b"gamma"));
        assert!(!contains_sorted_line(blob, b"zeta"));
        assert!(!contains_sorted_line(blob, b""));
        assert!(!contains_sorted_line(b"", b"alpha"));
        assert!(!contains_sorted_line(b"alpha\nbeta", b"bet"));
    }

    #[test]
    fn decompressed_whitelists_are_sorted_deduped_and_non_empty() {
        for (label, blob, allow_empty) in [
            ("ELF", &**ELF_SYMBOLS, false),
            ("Mach-O", &**MACHO_SYMBOLS, true),
            ("COFF", &**COFF_SYMBOLS, false),
        ] {
            let text = std::str::from_utf8(blob)
                .unwrap_or_else(|err| panic!("{label} 白名单必须是 ASCII: {err}"));
            let lines: Vec<&str> = text.lines().collect();
            if lines.is_empty() {
                assert!(
                    allow_empty,
                    "{label} 白名单规模异常，请重新运行 cargo xtask symbols fetch"
                );
                continue;
            }
            assert!(
                lines.len() >= 1_000 || allow_empty,
                "{label} 白名单规模异常（{} 条），请重新运行 cargo xtask symbols fetch",
                lines.len()
            );
            for line in &lines {
                assert!(!line.is_empty(), "{label} 白名单不应包含空行");
            }
            for pair in lines.windows(2) {
                assert!(
                    pair[0] < pair[1],
                    "{label} 白名单必须严格递增（排序且无重复）: {:?} vs {:?}",
                    pair[0],
                    pair[1]
                );
            }
        }
    }

    #[test]
    fn deny_list_rejects_unresolvable_symbols() {
        for name in [
            "__dso_handle",
            "_start",
            "__libc_start_main",
            "_GLOBAL_OFFSET_TABLE_",
            "__start_custom_section",
            "_ITM_registerTMCloneTable",
            "GLIBC_2.34",
            "__mh_execute_header",
        ] {
            assert!(is_denied(name), "永久拒绝名单应命中 {name}");
        }
        assert!(!is_denied("malloc"));
        assert!(!is_denied("start"));
        assert!(!is_denied("__dso_handle_extra"));
        assert!(!is_denied(""));
    }

    #[test]
    fn committed_assets_respect_deny_lists() {
        for (label, blob) in [
            ("ELF", &**ELF_SYMBOLS),
            ("Mach-O", &**MACHO_SYMBOLS),
            ("COFF", &**COFF_SYMBOLS),
        ] {
            let text = std::str::from_utf8(blob)
                .unwrap_or_else(|err| panic!("{label} 白名单必须是 ASCII: {err}"));
            for line in text.lines() {
                assert!(
                    !is_denied(line),
                    "{label} 资产不应包含永久拒绝符号 {line:?}"
                );
            }
        }
    }

    #[test]
    fn elf_whitelist_hits_system_c_abi_symbols() {
        for name in [
            "exit",
            "malloc",
            "free",
            "getenv",
            "printf",
            "setjmp",
            "strdup",
            "atoi",
            "calloc",
            "realloc",
            "environ",
            "stdout",
            "pthread_atfork",
            "pow",
        ] {
            assert!(
                is_whitelisted(name, ELF),
                "ELF 系统库符号 {name} 应命中白名单"
            );
        }
    }

    #[test]
    fn coff_whitelist_hits_win32_symbols() {
        for name in [
            "VirtualAlloc",
            "HeapAlloc",
            "CreateFileW",
            "NtAllocateVirtualMemory",
        ] {
            assert!(
                is_whitelisted(name, COFF),
                "Win32 符号 {name} 应命中 COFF 白名单"
            );
        }
        // Windows 名字与不存在的符号不应出现在 ELF 白名单里
        assert!(!is_whitelisted("VirtualAlloc", ELF));
        assert!(!is_whitelisted(
            "lib_unknown_definitely_missing_symbol_xyz",
            ELF
        ));
    }

    #[test]
    fn whitelist_rejects_missing_mangled_and_never_resolvable_symbols() {
        for name in [
            // 名字并非任何 resolver 作用域内的系统导出
            "lib_unknown_definitely_missing_symbol_xyz",
            "pure_lookup",
            "my_dso_local_fn",
            "sectioned_import",
            "maybe_missing",
            // Mangled / 非 C 标识符
            "_RNvNtCs1234_4core3ptr13drop_in_place",
            "_ZN9dso_local3fooEv",
            "?foo@@YAXH@Z",
            // 链接单元 / CRT 提供，运行期永不解析（生成时已剔除）
            "__dso_handle",
            "_start",
            "__libc_start_main",
            "_GLOBAL_OFFSET_TABLE_",
            "",
        ] {
            assert!(
                !is_whitelisted(name, ELF),
                "符号 {name} 不应命中 ELF 白名单"
            );
        }
    }

    #[test]
    fn whitelist_keeps_resolvable_runtime_symbols() {
        // 这些符号运行期确实可以动态解析，因此必须留在白名单里。
        for name in [
            "memcpy",
            "memset",
            "bcmp",
            "strlen",
            "dlsym",
            "dlopen",
            "__cxa_thread_atexit_impl",
        ] {
            assert!(
                is_whitelisted(name, ELF),
                "运行期可解析符号 {name} 应留在白名单中"
            );
        }
    }

    #[test]
    fn macho_whitelist_hits_logical_c_symbols_without_extra_underscore() {
        for name in ["_exit", "exit", "__cxa_atexit", "malloc"] {
            assert!(
                is_whitelisted(name, SymbolTarget::MachO),
                "Mach-O 逻辑符号 {name} 应命中白名单"
            );
        }
        assert!(!is_whitelisted("_malloc", SymbolTarget::MachO));
    }

    #[test]
    fn unknown_target_falls_back_to_all_partitions() {
        assert!(is_whitelisted("malloc", SymbolTarget::Unknown));
        assert!(is_whitelisted("VirtualAlloc", SymbolTarget::Unknown));
        assert!(!is_whitelisted(
            "lib_unknown_definitely_missing_symbol_xyz",
            SymbolTarget::Unknown
        ));
    }

    #[test]
    fn wasm_target_does_not_borrow_other_partitions() {
        // WebAssembly 没有系统动态库解析，不得借用 ELF / Mach-O / COFF 的并集。
        assert!(!is_whitelisted("malloc", SymbolTarget::Wasm));
        assert!(!is_whitelisted("VirtualAlloc", SymbolTarget::Wasm));
    }
}
