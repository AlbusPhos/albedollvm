// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/stubs/sym_resolve.rs

//! 多候选名动态符号解析桩源码生成。

use std::fmt::Write as _;

use lib_unknown::rand::core::random;

use super::literal::to_array_literal;

/// 动态符号解析失败时的行为策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ResolveFailure {
    /// 强未定义 / `dllimport`：输出诊断并 trap，永不返回空指针。
    PrintAndTrap,
    /// `extern_weak`：解析失败返回空指针。
    ReturnNull,
}

/// 生成支持多候选名回退的动态符号解析桩源码，返回 `(源码, 解析函数名)`。
///
/// 候选顺序依次尝试；所有候选为空或被过滤时返回两个空字符串；`level` 为混淆等级。
pub(crate) fn resolve_sym_multi<S: AsRef<str>>(
    syms: &[S],
    level: u8,
    failure: ResolveFailure,
) -> (String, String) {
    let candidates = collect_candidates(syms);
    if candidates.is_empty() {
        return (String::new(), String::new());
    }

    let c = super::next_symbol_seq();
    let resolver_fn = format!("_llvm_resolve_{c}_{}", random::<usize>());
    let code = render_resolve_fn(&candidates, level, failure, &resolver_fn);
    (code, resolver_fn)
}

fn collect_candidates<S: AsRef<str>>(syms: &[S]) -> Vec<Vec<u8>> {
    let mut candidates: Vec<Vec<u8>> = Vec::with_capacity(syms.len());
    for sym in syms {
        let raw_sym = sym.as_ref();
        let clean_sym = raw_sym
            .strip_prefix('\x01')
            .unwrap_or(raw_sym)
            .split('\0')
            .next()
            .unwrap_or("");
        if clean_sym.is_empty() {
            continue;
        }
        let mut bytes = Vec::with_capacity(clean_sym.len() + 1);
        bytes.extend_from_slice(clean_sym.as_bytes());
        bytes.push(0);
        if !candidates.iter().any(|existing| existing == &bytes) {
            candidates.push(bytes);
        }
    }
    candidates
}

fn render_resolve_fn(
    candidates: &[Vec<u8>],
    level: u8,
    failure: ResolveFailure,
    resolver_fn: &str,
) -> String {
    let count = candidates.len();
    let lits: Vec<String> = candidates.iter().map(|b| to_array_literal(b)).collect();
    let lens: Vec<usize> = candidates.iter().map(Vec::len).collect();

    let mut code = String::with_capacity(1024 + lits.iter().map(String::len).sum::<usize>());
    let _ = writeln!(
        code,
        r#"
#[inline(never)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {resolver_fn}() -> *const () {{"#
    );

    if failure == ResolveFailure::PrintAndTrap {
        code.push_str(
            r#"    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[inline(always)]
    unsafe fn __albedo_trap() -> ! {
        unsafe { core::arch::asm!("ud2", options(noreturn)) }
    }
    #[cfg(target_arch = "aarch64")]
    #[inline(always)]
    unsafe fn __albedo_trap() -> ! {
        unsafe { core::arch::asm!("brk #1", options(noreturn)) }
    }
    #[cfg(target_arch = "loongarch64")]
    #[inline(always)]
    unsafe fn __albedo_trap() -> ! {
        unsafe { core::arch::asm!("break 0", options(noreturn)) }
    }
    #[cfg(target_arch = "riscv64")]
    #[inline(always)]
    unsafe fn __albedo_trap() -> ! {
        unsafe { core::arch::asm!("ebreak", options(noreturn)) }
    }
    #[cfg(not(any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "loongarch64",
        target_arch = "riscv64"
    )))]
    compile_error!("resolve_declare: unsupported target architecture for PrintAndTrap");
"#,
        );
    }

    code.push_str(
        r#"    static CACHE: core::sync::atomic::AtomicPtr<()> =
        core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());
"#,
    );

    match failure {
        ResolveFailure::PrintAndTrap => {
            let _ = write!(
                code,
                r#"    let cached = CACHE.load(core::sync::atomic::Ordering::Acquire);
    if !cached.is_null() {{
        return cached;
    }}
"#
            );
        }
        ResolveFailure::ReturnNull => {
            let _ = write!(
                code,
                r#"    static DONE: core::sync::atomic::AtomicBool =
        core::sync::atomic::AtomicBool::new(false);
    if DONE.load(core::sync::atomic::Ordering::Acquire) {{
        return CACHE.load(core::sync::atomic::Ordering::Relaxed);
    }}
"#
            );
        }
    }

    if level == 0 {
        for (idx, lit) in lits.iter().enumerate() {
            let _ = writeln!(code, "    obfstr::obfbytes!(let raw_{idx} = &{lit};);");
        }
    } else {
        let lv = level.clamp(1, 3);
        for (idx, lit) in lits.iter().enumerate() {
            let _ = writeln!(code, "    let tmp_{idx} = obfstr2::b{lv}!({lit});");
        }
    }

    let _ = writeln!(code, "    let candidates: [&core::ffi::CStr; {count}] = [");
    if level == 0 {
        for idx in 0..count {
            let _ = writeln!(
                code,
                "        unsafe {{ core::ffi::CStr::from_bytes_with_nul_unchecked(raw_{idx}) }},"
            );
        }
    } else {
        for (idx, len) in lens.iter().enumerate() {
            let _ = writeln!(
                code,
                "        unsafe {{ core::ffi::CStr::from_bytes_with_nul_unchecked(\
core::slice::from_raw_parts(tmp_{idx}.as_ptr(), {len})) }},"
            );
        }
    }

    code.push_str(
        r#"    ];
    let addr = 'resolve: loop {
        for cstr in candidates {
            if let Some(addr) = unsafe { lib_unknown_sys::resolve::resolve::<*const ()>(cstr) } {
                break 'resolve addr;
            }
        }
        break 'resolve core::ptr::null()
    };
"#,
    );

    match failure {
        ResolveFailure::PrintAndTrap => {
            code.push_str(
                r#"    let addr = if addr.is_null() {
        lib_unknown_sys::io::eprint(b"albedollvm: failed to resolve dynamic symbol\n");
        unsafe { __albedo_trap() }
    } else {
        addr
    };
    CACHE.store(addr as *mut (), core::sync::atomic::Ordering::Release);
    addr
}
"#,
            );
        }
        ResolveFailure::ReturnNull => {
            code.push_str(
                r#"    CACHE.store(addr as *mut (), core::sync::atomic::Ordering::Relaxed);
    DONE.store(true, core::sync::atomic::Ordering::Release);
    addr
}
"#,
            );
        }
    }

    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_candidate_and_render_pure() {
        let candidates = collect_candidates(&["foo\0", "_foo@12", "\x01foo\0", ""]);
        assert_eq!(candidates, vec![b"foo\0".to_vec(), b"_foo@12\0".to_vec()]);

        let trapped = render_resolve_fn(
            &candidates,
            1,
            ResolveFailure::PrintAndTrap,
            "_test_resolve",
        );
        assert!(trapped.contains("pub unsafe extern \"C\" fn _test_resolve()"));
        assert!(trapped.contains("obfstr2::b1!"));
        assert!(trapped.contains("CACHE.store"));
        assert!(trapped.contains("lib_unknown_sys::io::eprint"));
        assert!(trapped.contains("__albedo_trap"));
        assert!(trapped.contains("asm!(\"ud2\""));

        let nullable = render_resolve_fn(
            &candidates,
            0,
            ResolveFailure::ReturnNull,
            "_test_resolve_null",
        );
        assert!(nullable.contains("pub unsafe extern \"C\" fn _test_resolve_null()"));
        assert!(nullable.contains("obfstr::obfbytes!"));
        assert!(nullable.contains("DONE.store(true"));
        assert!(!nullable.contains("lib_unknown_sys::io::eprint"));
        assert!(!nullable.contains("__albedo_trap"));
    }
}
