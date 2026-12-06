// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// tests/test_resolve_declare.rs

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

/// 提取某个函数定义所引用的属性组文本（`attributes #N = { ... }`）
fn attr_group_for(ir: &str, fn_name: &str) -> String {
    let define_line = ir
        .lines()
        .find(|line| line.starts_with("define") && line.contains(&format!("@{fn_name}(")))
        .unwrap_or_else(|| panic!("未找到 {fn_name} 的函数定义"));

    let group = define_line
        .split_whitespace()
        .find_map(|token| token.strip_prefix('#'))
        .unwrap_or_else(|| panic!("{fn_name} 未引用属性组: {define_line}"));

    ir.lines()
        .find(|line| {
            line.trim_start()
                .starts_with(&format!("attributes #{group} ="))
        })
        .unwrap_or_else(|| panic!("未找到属性组 #{group}"))
        .to_owned()
}

#[test]
fn test_rd_opt_thunk_and_fallback_paths() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "nightly-2026-04-02"
        target = "x86_64-unknown-linux-gnu"

        [resolve_declare]
        enabled = true
        level = 1
        other_pct = 100
    "#;

    let (ir, logs) = common::run_opt("resolve.ll", "rd,verify", toml);

    assert!(
        logs.contains("发现 11 个外部声明"),
        "候选声明数量不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("原地跳板 5 个"),
        "跳板数量不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("彻底移除 6 个外部声明，保留 0 个常量级引用声明"),
        "解析统计不匹配，日志:\n{logs}"
    );

    // 普通非变参强符号函数：原地改写为 internal 跳板
    assert!(ir.contains("define internal ptr @malloc("));
    assert!(ir.contains("define internal void @free("));
    assert!(ir.contains("define internal ptr @getenv("));
    assert!(ir.contains("define internal ptr @pure_lookup("));
    // 名字含 `dso_local` 子串的普通 C 符号不应被误判为 dso_local
    assert!(ir.contains("define internal ptr @my_dso_local_fn("));
    assert!(!ir.contains("declare ptr @malloc("));
    assert!(!ir.contains("declare void @free("));
    assert!(!ir.contains("declare ptr @getenv("));
    assert!(!ir.contains("declare ptr @pure_lookup("));
    assert!(!ir.contains("declare ptr @my_dso_local_fn("));

    // 调用点 / PHI / 全局函数指针表均无需改动，直接指向 internal 跳板
    assert!(ir.contains("call ptr @malloc(i64 16)"));
    assert!(ir.contains("phi ptr [ @malloc, %left ], [ @free, %right ]"));
    assert!(ir.contains("@keep_table = global [1 x ptr] [ptr @getenv]"));

    // 跳板必须剥离 nocallback / 内存效应 / speculatable 等失效属性
    let pure_attrs = attr_group_for(&ir, "pure_lookup");
    for forbidden in [
        "nocallback",
        "memory(",
        "speculatable",
        "willreturn",
        "nosync",
        "builtin",
    ] {
        assert!(
            !pure_attrs.contains(forbidden),
            "跳板定义不应保留 {forbidden}: {pure_attrs}"
        );
    }
    assert!(
        pure_attrs.contains("nounwind") && pure_attrs.contains("uwtable"),
        "安全属性应被保留: {pure_attrs}"
    );

    // 变参函数 / 弱符号 / 全局数据 / __imp__ 槽 / returns_twice / 自定义 section：
    // 走指令级替换兜底
    assert!(!ir.contains("declare i32 @printf("));
    assert!(!ir.contains("declare ptr @setjmp_like("));
    assert!(!ir.contains("declare ptr @sectioned_import("));
    assert!(ir.contains("call i32 (ptr, ...) %sym_ptr(ptr null)"));
    assert!(!ir.contains("declare extern_weak ptr @maybe_missing("));
    assert!(!ir.contains("@environ = external global ptr"));
    assert!(!ir.contains("@__imp_slot_only = external global ptr"));

    // 默认安全策略：Mangled（Rust / C++）、dso_local 与 hidden 可见性声明不做动态解析
    assert!(ir.contains("declare dso_local ptr @local_static_impl("));
    assert!(ir.contains("declare hidden ptr @hidden_static_impl("));
    assert!(ir.contains("declare void @_RNvNtCs1234_4core3ptr13drop_in_place("));

    // 解析桩函数应已内化并出现在模块中
    assert!(ir.contains("@_llvm_resolve_"));
}

#[test]
fn test_rd_resolve_mangled_and_dso_local_explicit() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "nightly-2026-04-02"
        target = "x86_64-unknown-linux-gnu"

        [resolve_declare]
        enabled = true
        level = 1
        other_pct = 100
        resolve_mangled_imports = true
        resolve_dso_local = true
        resolve_hidden_visibility = true
    "#;

    let (ir, logs) = common::run_opt("resolve.ll", "rd,verify", toml);
    assert!(
        logs.contains("发现 15 个外部声明"),
        "候选声明数量不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("原地跳板 9 个"),
        "跳板数量不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("彻底移除 6 个外部声明，保留 0 个常量级引用声明"),
        "解析统计不匹配，日志:\n{logs}"
    );

    assert!(ir.contains("define internal ptr @local_static_impl("));
    assert!(ir.contains("define internal ptr @hidden_static_impl("));
    assert!(ir.contains("define internal void @_RNvNtCs1234_4core3ptr13drop_in_place("));
    // Mangled 名字含 `dso_local` 子串时不应被误判
    assert!(ir.contains("define internal ptr @_ZN9dso_local3fooEv("));
    assert!(!ir.contains("declare dso_local ptr @local_static_impl("));
    assert!(!ir.contains("declare hidden ptr @hidden_static_impl("));
    assert!(!ir.contains("declare void @_RNvNtCs1234_4core3ptr13drop_in_place("));
    assert!(!ir.contains("declare ptr @_ZN9dso_local3fooEv("));
}

#[test]
fn test_rd_opt_disabled() {
    let toml = r#"
        [resolve_declare]
        enabled = false
    "#;

    let (ir, logs) = common::run_opt("resolve.ll", "rd,verify", toml);
    assert!(logs.contains("Pass 已在配置中禁用，跳过。"));
    assert!(ir.contains("declare ptr @malloc("));
    assert!(ir.contains("@environ = external global ptr"));
}

// ============================ Cargo 端到端测试 ============================

/// 启用 ResolveDeclare 的 e2e 配置（沿用 `so` e2e 的 talc 分配器设置）
const RD_E2E_TOML_ON: &str = r#"
    [rust_toolchain]
    toolchain = "nightly-2026-04-02"
    allocator = "talc"

    [resolve_declare]
    enabled = true
    level = 0
    other_pct = 100
    enable_builtins = false

"#;

/// 基线配置：同一条管线但关闭 Pass，用于差分对比动态符号表
const RD_E2E_TOML_OFF: &str = r#"
    [rust_toolchain]
    toolchain = "nightly-2026-04-02"
    allocator = "talc"

    [resolve_declare]
    enabled = false
"#;

/// 走默认 C ABI 解析路径、且不在内置保留表中的符号。
/// 断言方式为「基线中存在但 rd 构建中必须消失」，因此多列无害。
fn must_be_resolved_symbols() -> &'static [&'static str] {
    &[
        // Unix / libc
        "malloc",
        "calloc",
        "realloc",
        "free",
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

fn le_u16(bytes: &[u8], off: usize) -> Option<u16> {
    let raw = bytes.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes(raw.try_into().ok()?))
}

fn le_u32(bytes: &[u8], off: usize) -> Option<u32> {
    let raw = bytes.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes(raw.try_into().ok()?))
}

fn le_u64(bytes: &[u8], off: usize) -> Option<u64> {
    let raw = bytes.get(off..off.checked_add(8)?)?;
    Some(u64::from_le_bytes(raw.try_into().ok()?))
}

/// 读取 `off` 处的 NUL 结尾字符串
fn cstr_at(bytes: &[u8], off: usize) -> Option<String> {
    let tail = bytes.get(off..)?;
    let end = tail.iter().position(|&byte| byte == 0)?;
    Some(String::from_utf8_lossy(&tail[..end]).into_owned())
}

/// 解析 ELF64（小端）的 `.dynsym`，返回所有 `SHN_UNDEF` 动态符号名
fn elf_undefined_dynamic_symbols(bytes: &[u8]) -> Option<BTreeSet<String>> {
    if bytes.len() < 64 || bytes.get(0..4)? != b"\x7fELF" {
        return None;
    }
    // 仅支持 64-bit 小端（ELFCLASS64 = 2, ELFDATA2LSB = 1）
    if bytes.get(4)? != &2 || bytes.get(5)? != &1 {
        return None;
    }
    let shoff = le_u64(bytes, 0x28)? as usize;
    let shentsize = le_u16(bytes, 0x3A)? as usize;
    let shnum = le_u16(bytes, 0x3C)? as usize;
    if shoff == 0 || shnum == 0 || shentsize < 64 {
        return None;
    }

    let mut out = BTreeSet::new();
    for idx in 0..shnum {
        let base = shoff.checked_add(idx.checked_mul(shentsize)?)?;
        // SHT_DYNSYM = 11
        if le_u32(bytes, base + 4)? != 11 {
            continue;
        }
        let sym_off = le_u64(bytes, base + 24)? as usize;
        let sym_size = le_u64(bytes, base + 32)? as usize;
        let str_index = le_u32(bytes, base + 40)? as usize;
        let sym_entsize = le_u64(bytes, base + 56)? as usize;
        if sym_entsize < 24 {
            continue;
        }

        let str_hdr = shoff.checked_add(str_index.checked_mul(shentsize)?)?;
        let str_off = le_u64(bytes, str_hdr + 24)? as usize;
        let str_size = le_u64(bytes, str_hdr + 32)? as usize;

        let count = sym_size / sym_entsize;
        for sym_idx in 0..count {
            let sym = sym_off.checked_add(sym_idx.checked_mul(sym_entsize)?)?;
            let st_name = le_u32(bytes, sym)? as usize;
            let st_shndx = le_u16(bytes, sym + 6)?;
            // SHN_UNDEF = 0
            if st_shndx != 0 || st_name == 0 || st_name >= str_size {
                continue;
            }
            if let Some(name) = cstr_at(bytes, str_off + st_name)
                && !name.is_empty()
            {
                out.insert(name);
            }
        }
    }
    Some(out)
}

/// 解析 PE（PE32 / PE32+）的导入目录，返回所有按名导入的符号
fn pe_imported_symbols(bytes: &[u8]) -> Option<BTreeSet<String>> {
    if bytes.len() < 0x40 || bytes.get(0..2)? != b"MZ" {
        return None;
    }
    let pe = le_u32(bytes, 0x3C)? as usize;
    if bytes.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let coff = pe + 4;
    let num_sections = le_u16(bytes, coff + 2)? as usize;
    let size_opt = le_u16(bytes, coff + 16)? as usize;
    let opt = coff + 20;
    let magic = le_u16(bytes, opt)?;
    let (is_pe64, dir_off) = match magic {
        0x20b => (true, opt + 112),
        0x10b => (false, opt + 96),
        _ => return None,
    };

    // DataDirectory[1] = Import Table
    let import_rva = le_u32(bytes, dir_off + 8)? as usize;
    let import_size = le_u32(bytes, dir_off + 12)? as usize;
    if import_rva == 0 || import_size == 0 {
        return Some(BTreeSet::new());
    }

    // RVA -> 文件偏移映射
    let sections_off = opt + size_opt;
    let mut sections: Vec<(usize, usize, usize)> = Vec::with_capacity(num_sections);
    for idx in 0..num_sections {
        let sec = sections_off.checked_add(idx.checked_mul(40)?)?;
        let virtual_size = le_u32(bytes, sec + 8)? as usize;
        let virtual_addr = le_u32(bytes, sec + 12)? as usize;
        let raw_size = le_u32(bytes, sec + 16)? as usize;
        let raw_ptr = le_u32(bytes, sec + 20)? as usize;
        sections.push((virtual_addr, virtual_size.max(raw_size), raw_ptr));
    }
    let rva_to_off = |rva: usize| -> Option<usize> {
        sections
            .iter()
            .find(|(va, size, _)| rva >= *va && rva < *va + *size)
            .map(|(va, _, ptr)| ptr + (rva - *va))
    };

    let mut out = BTreeSet::new();
    let mut desc = rva_to_off(import_rva)?;
    loop {
        let orig_first_thunk = le_u32(bytes, desc)? as usize;
        let name_rva = le_u32(bytes, desc + 12)? as usize;
        let first_thunk = le_u32(bytes, desc + 16)? as usize;
        if orig_first_thunk == 0 && name_rva == 0 && first_thunk == 0 {
            break;
        }

        let thunk_rva = if orig_first_thunk != 0 {
            orig_first_thunk
        } else {
            first_thunk
        };
        if thunk_rva != 0 {
            let mut thunk = rva_to_off(thunk_rva)?;
            loop {
                let entry = if is_pe64 {
                    le_u64(bytes, thunk)? as usize
                } else {
                    le_u32(bytes, thunk)? as usize
                };
                if entry == 0 {
                    break;
                }
                let ordinal_flag = if is_pe64 { 1usize << 63 } else { 1usize << 31 };
                if entry & ordinal_flag == 0
                    && let Some(by_name) = rva_to_off(entry)
                    // IMAGE_IMPORT_BY_NAME: Hint(u16) + Name
                    && let Some(name) = cstr_at(bytes, by_name + 2)
                    && !name.is_empty()
                {
                    out.insert(name);
                }
                thunk += if is_pe64 { 8 } else { 4 };
            }
        }
        desc += 20;
    }
    Some(out)
}

/// 借助外部 `nm` 兜底（主要覆盖 macOS Mach-O）
fn symbols_via_nm(path: &Path) -> Option<BTreeSet<String>> {
    for args in [vec!["-D", "--undefined-only"], vec!["-u"], vec!["-gU"]] {
        let Ok(output) = Command::new("nm").args(&args).arg(path).output() else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut set = BTreeSet::new();
        for line in text.lines() {
            let Some(name) = line.split_whitespace().next_back() else {
                continue;
            };
            if !name.is_empty() {
                set.insert(name.to_owned());
            }
        }
        if !set.is_empty() {
            return Some(set);
        }
    }
    None
}

/// 读取二进制的未定义动态符号集合（ELF / PE 原生解析，Mach-O 走 `nm` 兜底）
fn undefined_dynamic_symbols(path: &Path) -> BTreeSet<String> {
    let bytes = fs::read(path).unwrap_or_else(|err| panic!("读取 {} 失败: {err}", path.display()));
    if let Some(set) = elf_undefined_dynamic_symbols(&bytes) {
        return set;
    }
    if let Some(set) = pe_imported_symbols(&bytes) {
        return set;
    }
    if let Some(set) = symbols_via_nm(path) {
        return set;
    }
    panic!(
        "无法解析 {} 的动态未定义符号表（ELF / PE / nm 均失败）",
        path.display()
    );
}

/// 端到端校验：
/// 1. 运行期正确性 —— 解析桩 / 跳板 ABI 必须保证程序正常运行；
/// 2. 差分对比动态符号表 —— Pass 只能移除导入，不能新增导入。
fn run_rd_e2e(suite: &str) {
    // 基线：同一条管线但关闭 Pass，用于差分对比
    let base_bin = common::build_demo_atest(&format!("{suite}-base"), "rd", Some(RD_E2E_TOML_OFF));
    let rd_bin = common::build_demo_atest(suite, "rd", Some(RD_E2E_TOML_ON));

    // 1) 运行期正确性：任何被改写的导入若解析失败或 ABI 转发错误都会直接崩溃
    let status = Command::new(&rd_bin)
        .args(["--check-flow"])
        .status()
        .expect("Failed to run atest --check-flow");
    assert!(
        status.success(),
        "atest --check-flow 失败：动态解析桩或跳板 ABI 转发有误"
    );

    // 2) 差分对比动态未定义符号表
    let base = undefined_dynamic_symbols(&base_bin);
    let rd = undefined_dynamic_symbols(&rd_bin);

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

#[cfg(unix)]
#[test]
fn test_rd_cargo_project_e2e_unix() {
    run_rd_e2e("rd-unix");
}

#[cfg(windows)]
#[test]
fn test_rd_cargo_project_e2e_windows() {
    run_rd_e2e("rd-windows");
}
