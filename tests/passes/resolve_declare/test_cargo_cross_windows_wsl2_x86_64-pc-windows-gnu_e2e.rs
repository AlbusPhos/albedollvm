// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_e2e.rs

//
// 场景：WSL2 内交叉编译到 Windows（x86_64-pc-windows-gnu）并在真实 Windows 上运行（interop）——
// 1. 运行期正确性：Windows 解析桩 / 跳板 ABI 必须保证程序正常运行；
// 2. 差分对比 PE 导入表：Pass 只能移除导入，不能新增导入。

#![cfg(all(target_os = "linux", target_arch = "x86_64", albedollvm_wsl2))]

#[path = "../../common/mod.rs"]
mod common;

use std::path::PathBuf;

const RD_CROSS_TOML_ON: &str = r#"
    [rust_toolchain]
    toolchain = "__TEST_TOOLCHAIN__"
    target = "x86_64-pc-windows-gnu"
    allocator = "talc"

    [resolve_declare]
    enabled = true
    other_level = 0
    other_pct = 100
"#;

const RD_CROSS_TOML_OFF: &str = r#"
    [rust_toolchain]
    toolchain = "__TEST_TOOLCHAIN__"
    target = "x86_64-pc-windows-gnu"
    allocator = "talc"

    [resolve_declare]
    enabled = false
"#;

/// 走默认 C ABI 解析路径、且不属于解析桩自身依赖的 Windows 符号。
///
/// `EnterCriticalSection` / `Sleep` / `TlsGetValue` / `VirtualProtect` 等会被
/// `lib-unknown-sys` 的 Windows 解析桩自身使用，按设计保留为导入。
fn must_be_resolved_symbols() -> &'static [&'static str] {
    &[
        "HeapAlloc",
        "HeapFree",
        "HeapReAlloc",
        "VirtualAlloc",
        "VirtualFree",
        "GetSystemTimeAsFileTime",
        "QueryPerformanceCounter",
        "QueryPerformanceFrequency",
        "CreateFileW",
        "CreateFileMappingA",
        "CreateThread",
        "ReadFile",
        "WriteFile",
        "CloseHandle",
        "GetStdHandle",
        "WriteConsoleW",
        "GetConsoleMode",
        "SetConsoleMode",
        "MultiByteToWideChar",
        "WideCharToMultiByte",
        "GetEnvironmentVariableW",
        "SetEnvironmentVariableW",
        "GetCurrentProcessId",
        "GetCurrentThreadId",
        "GetModuleHandleA",
        "GetModuleHandleW",
        "GetModuleHandleExW",
        "GetProcAddress",
        "GetFileInformationByHandle",
        "GetFileInformationByHandleEx",
        "GetFullPathNameW",
        "GetCurrentDirectoryW",
        "GetProcessHeap",
        "GetSystemInfo",
        "MapViewOfFile",
        "UnmapViewOfFile",
        "DuplicateHandle",
        "FlsAlloc",
        "FlsFree",
        "FlsSetValue",
        "RtlAllocateHeap",
        "RtlFreeHeap",
        "RtlReAllocateHeap",
        "NtAllocateVirtualMemory",
    ]
}

fn build_cross(suite_tag: &str, custom_toml: &str) -> PathBuf {
    common::build_demo_for_target(
        "resolve_declare",
        suite_tag,
        "rd",
        Some(custom_toml),
        Some(common::WINDOWS_GNU_TARGET),
    )
}

#[test]
fn run() {
    // 基线：同一条管线但关闭 Pass，用于差分对比 PE 导入表
    let base_bin = build_cross("rd-cross-base-wsl2", RD_CROSS_TOML_OFF);
    let rd_bin = build_cross("rd-cross-on-wsl2", RD_CROSS_TOML_ON);

    // 运行期正确性：Windows 解析桩 / 跳板 ABI 错误会在此崩溃
    common::run_demo(&rd_bin, &[]);

    let base = common::undefined_dynamic_symbols(&base_bin);
    let rd = common::undefined_dynamic_symbols(&rd_bin);

    assert!(
        !base.is_empty(),
        "基线 PE 二进制没有任何导入符号，差分对比无意义"
    );

    let added: Vec<&String> = rd.difference(&base).collect();
    assert!(
        added.is_empty(),
        "ResolveDeclare 不应引入新的 PE 导入符号: {added:?}"
    );

    assert!(
        rd.len() < base.len(),
        "ResolveDeclare 应当至少移除一个 PE 导入: base={} rd={}",
        base.len(),
        rd.len()
    );

    let leaked: Vec<&str> = must_be_resolved_symbols()
        .iter()
        .copied()
        .filter(|sym| base.contains(*sym) && rd.contains(*sym))
        .collect();
    assert!(
        leaked.is_empty(),
        "以下 Windows 符号应被动态解析，但仍残留在 PE 导入表中: {leaked:?}"
    );

    let removed: Vec<&str> = must_be_resolved_symbols()
        .iter()
        .copied()
        .filter(|sym| base.contains(*sym) && !rd.contains(*sym))
        .collect();
    assert!(
        removed.len() >= 5,
        "基线中应至少有 5 个可解析的 Windows 符号被移除，实际: {removed:?}"
    );

    println!(
        "[OK] rd-cross: PE 导入符号 {} -> {}（移除 {} 个）",
        base.len(),
        rd.len(),
        base.len() - rd.len()
    );
}
