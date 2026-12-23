// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_cargo_e2e.rs

//
// 场景：构建与动态符号差分校验——Pass 只能移除导入，不能新增导入；
// 运行期正确性见 `test_cargo_stress.rs` 与相应 no_import 用例。

#[path = "../../common/mod.rs"]
mod common;

use std::path::PathBuf;

/// 启用 ResolveDeclare 的压测配置（沿用 `so` e2e 的 talc 分配器设置）
const RD_E2E_TOML_ON: &str = r#"
    [rust_toolchain]
    toolchain = "__TEST_TOOLCHAIN__"
    allocator = "talc"

    [resolve_declare]
    enabled = true
    other_level = 0
    other_pct = 100

"#;

/// 基线配置：同一条管线但关闭 Pass，用于差分对比动态符号表
const RD_E2E_TOML_OFF: &str = r#"
    [rust_toolchain]
    toolchain = "__TEST_TOOLCHAIN__"
    allocator = "talc"

    [resolve_declare]
    enabled = false
"#;

/// 走默认 C ABI 解析路径、且不在内置保留表中的符号。
/// 断言方式为「基线中存在但 rd 构建中必须消失」，因此多列无害。
///
/// 不含 `malloc` / `calloc` / `free`：压测样例链接了 `zstd-sys` 的 C 目标文件，
/// 其中的分配调用不经过 rustc，Pass 无法触及。
fn must_be_resolved_symbols() -> &'static [&'static str] {
    &[
        // Unix / libc
        "realloc",
        "getenv",
        "setenv",
        "printf",
        "fprintf",
        "fwrite",
        "fputs",
        "open",
        "open64",
        "close",
        "read",
        "write",
        "lseek",
        "mmap",
        "mmap64",
        "munmap",
        "mprotect",
        "pthread_create",
        "pthread_join",
        "pthread_mutex_lock",
        "pthread_mutex_unlock",
        "clock_gettime",
        "nanosleep",
        "getrandom",
        "poll",
        "epoll_create1",
        "epoll_ctl",
        "epoll_wait",
        "sched_yield",
        "sigaltstack",
        "sysconf",
        // Windows / Win32
        "HeapAlloc",
        "HeapFree",
        "HeapReAlloc",
        "VirtualAlloc",
        "VirtualFree",
        "GetSystemTimeAsFileTime",
        "QueryPerformanceCounter",
        "QueryPerformanceFrequency",
        "EnterCriticalSection",
        "LeaveCriticalSection",
        "InitializeCriticalSection",
        "DeleteCriticalSection",
        "CreateFileW",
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
        "RtlAllocateHeap",
        "RtlFreeHeap",
        "RtlReAllocateHeap",
        "NtAllocateVirtualMemory",
    ]
}

fn build_stress(suite_tag: &str, custom_toml: &str) -> PathBuf {
    common::build_stress_sample(common::StressOptions {
        suite_tag,
        passes: "rd",
        custom_toml: Some(custom_toml),
        // 动态符号差分要求插件同时改写 std CGU，否则预编译 std 导入保持原样。
        force_build_std: true,
        ..Default::default()
    })
}

fn run_rd_e2e(suite: &str) {
    // 基线：同一条管线但关闭 Pass，用于差分对比
    let base_bin = build_stress(&format!("{suite}-base"), RD_E2E_TOML_OFF);
    let rd_bin = build_stress(suite, RD_E2E_TOML_ON);

    // 2) 差分对比动态未定义符号表
    let base = common::undefined_dynamic_symbols(&base_bin);
    let rd = common::undefined_dynamic_symbols(&rd_bin);

    assert!(
        !base.is_empty(),
        "基线二进制没有任何未定义动态符号，差分对比无意义"
    );

    let added: Vec<&String> = rd.difference(&base).collect();
    assert!(
        added.is_empty(),
        "ResolveDeclare 不应引入新的未定义动态符号: {added:?}"
    );

    assert!(
        rd.len() < base.len(),
        "ResolveDeclare 应当至少移除一个导入: base={} rd={}",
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
        "以下符号应被动态解析，但仍残留在导入表中: {leaked:?}"
    );

    println!(
        "[OK] {suite}: 动态未定义符号 {} -> {}（移除 {} 个）",
        base.len(),
        rd.len(),
        base.len() - rd.len()
    );
}

#[test]
fn run() {
    let suite = if cfg!(windows) {
        "rd-windows"
    } else {
        "rd-unix"
    };
    run_rd_e2e(suite);
}
