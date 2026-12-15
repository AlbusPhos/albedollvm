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

/// 生成支持多候选名回退的动态符号解析桩源码（候选顺序依次尝试）。
pub(crate) fn resolve_sym_multi<S: AsRef<str>>(syms: &[S], level: u8) -> (String, String) {
    let candidates = collect_candidates(syms);
    if candidates.is_empty() {
        return (String::new(), String::new());
    }

    let c = super::next_symbol_seq();
    let resolver_fn = format!("_llvm_resolve_{c}_{}", random::<usize>());
    let code = render_resolve_fn(&candidates, level, &resolver_fn);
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

fn render_resolve_fn(candidates: &[Vec<u8>], level: u8, resolver_fn: &str) -> String {
    let count = candidates.len();
    let lits: Vec<String> = candidates.iter().map(|b| to_array_literal(b)).collect();
    let lens: Vec<usize> = candidates.iter().map(Vec::len).collect();

    let mut code = String::with_capacity(1024 + lits.iter().map(String::len).sum::<usize>());
    let _ = writeln!(
        code,
        r#"
#[inline(never)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {resolver_fn}() -> *const () {{
    static CACHE: core::sync::atomic::AtomicPtr<()> =
        core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());
    let cached = CACHE.load(core::sync::atomic::Ordering::Acquire);
    if !cached.is_null() {{
        return cached;
    }}"#
    );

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

    let _ = write!(
        code,
        r#"    ];
    let addr = 'resolve: loop {{
        for cstr in candidates {{
            if let Some(addr) = unsafe {{ lib_unknown_sys::resolve::resolve::<*const ()>(cstr) }} {{
                break 'resolve addr;
            }}
        }}
        break 'resolve core::ptr::null()
    }};
    CACHE.store(addr as *mut (), core::sync::atomic::Ordering::Release);
    addr
}}
"#
    );

    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_candidate_and_render_pure() {
        let candidates = collect_candidates(&["foo\0", "_foo@12", "\x01foo\0", ""]);
        assert_eq!(candidates, vec![b"foo\0".to_vec(), b"_foo@12\0".to_vec()]);
        let code = render_resolve_fn(&candidates, 1, "_test_resolve");
        assert!(code.contains("pub unsafe extern \"C\" fn _test_resolve()"));
        assert!(code.contains("obfstr2::b1!"));
        assert!(code.contains("CACHE.store"));
    }
}
