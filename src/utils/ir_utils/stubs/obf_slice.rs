// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/stubs/obf_slice.rs

//! 常量切片混淆（`obfstr` / `obfstr2`）运行期解密桩源码生成。

use std::fmt::Write as _;

use lib_unknown::rand::core::random;

use super::literal::to_array_literal;

/// 支持多态数组混淆的基元位宽描述
pub(crate) trait ObfElement: Copy + std::fmt::LowerHex {
    const TYPE_NAME: &'static str;
    const MACRO_PREFIX: &'static str;
    const SYMBOL_TAG: &'static str;

    /// 将元素追加为 `obfstr::obfbytes!` 所需的小端字节
    fn append_le_bytes(self, out: &mut Vec<u8>);
}

impl ObfElement for u8 {
    const TYPE_NAME: &'static str = "u8";
    const MACRO_PREFIX: &'static str = "b";
    const SYMBOL_TAG: &'static str = "bytes";

    fn append_le_bytes(self, out: &mut Vec<u8>) {
        out.push(self);
    }
}

impl ObfElement for u16 {
    const TYPE_NAME: &'static str = "u16";
    const MACRO_PREFIX: &'static str = "w";
    const SYMBOL_TAG: &'static str = "words";

    fn append_le_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

impl ObfElement for u32 {
    const TYPE_NAME: &'static str = "u32";
    const MACRO_PREFIX: &'static str = "d";
    const SYMBOL_TAG: &'static str = "dwords";

    fn append_le_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

impl ObfElement for u64 {
    const TYPE_NAME: &'static str = "u64";
    const MACRO_PREFIX: &'static str = "q";
    const SYMBOL_TAG: &'static str = "qwords";

    fn append_le_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

impl ObfElement for u128 {
    const TYPE_NAME: &'static str = "u128";
    const MACRO_PREFIX: &'static str = "dq";
    const SYMBOL_TAG: &'static str = "dqwords";

    fn append_le_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

/// 为 `items` 生成多态数组解密函数源码，返回 `(源码, 函数名, lazy)`。
///
/// `level` 须在 `0..=3`（由配置 `finalize()` 保证）：`level == 0` 使用 `obfstr::obfbytes!`，
/// `1..=3` 使用 `obfstr2` 对应宽元素宏；`lazy == true` 生成 `extern "C" fn() -> *const T`
/// （`obfstr2::lazy::OnceLock` 堆驻留），`false` 生成 `extern "C" fn(out_buf: *mut T, buf_len: usize) -> i32`
/// （`buf_len` 为元素个数，返回 `0`/`-1` 表示成功/失败）。
pub(crate) fn slice2fn<T: ObfElement>(
    items: &[T],
    level: u8,
    lazy: bool,
) -> (String, String, bool) {
    let c = super::next_symbol_seq();
    let func = format!("_llvm_{}_{}_{}", T::SYMBOL_TAG, c, random::<usize>());
    let code = render_slice_fn(items, level, lazy, &func);
    (code, func, lazy)
}

/// 纯模板渲染：给定函数名生成完整 Rust 源码。
fn render_slice_fn<T: ObfElement>(items: &[T], level: u8, lazy: bool, func: &str) -> String {
    let ty = T::TYPE_NAME;
    let len = items.len();
    let mut code = String::with_capacity(720 + items.len() * 8);

    if level == 0 {
        let mut bytes = Vec::with_capacity(items.len() * 16);
        for item in items {
            item.append_le_bytes(&mut bytes);
        }
        let byte_lit = to_array_literal(&bytes);
        if lazy {
            let aligned = format!("__Obfstr0Aligned_{func}");
            let _ = write!(
                code,
                r#"
#[repr(C, align(16))]
struct {aligned} {{
    data: [{ty}; {len}],
}}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {func}() -> *const {ty} {{
    static S: obfstr2::lazy::OnceLock<alloc::boxed::Box<{aligned}>> =
        obfstr2::lazy::OnceLock::new();
    S.call_once(|| {{
        obfstr::obfbytes!(let raw = &{byte_lit};);
        let mut data = [{ty}::default(); {len}];
        let mut src = raw.chunks_exact(core::mem::size_of::<{ty}>());
        for item in &mut data {{
            let Some(chunk) = src.next() else {{
                return alloc::boxed::Box::new({aligned} {{ data }});
            }};
            let Ok(bytes) = <[u8; core::mem::size_of::<{ty}>()]>::try_from(chunk) else {{
                return alloc::boxed::Box::new({aligned} {{ data }});
            }};
            *item = {ty}::from_le_bytes(bytes);
        }}
        alloc::boxed::Box::new({aligned} {{ data }})
    }}).data.as_ptr()
}}
"#
            );
        } else {
            let _ = write!(
                code,
                r#"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {func}(out_buf: *mut {ty}, buf_len: usize) -> i32 {{
    if out_buf.is_null() || buf_len < {len} {{
        return -1;
    }}
    obfstr::obfbytes!(let raw = &{byte_lit};);
    let mut src = raw.chunks_exact(core::mem::size_of::<{ty}>());
    unsafe {{
        for idx in 0..{len} {{
            let Some(chunk) = src.next() else {{
                return -1;
            }};
            let Ok(bytes) = <[u8; core::mem::size_of::<{ty}>()]>::try_from(chunk) else {{
                return -1;
            }};
            out_buf.add(idx).write({ty}::from_le_bytes(bytes));
        }}
    }}
    0
}}
"#
            );
        }
    } else {
        let macro_prefix = T::MACRO_PREFIX;
        let array_lit = to_array_literal(items);
        if lazy {
            let _ = write!(
                code,
                r#"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {func}() -> *const {ty} {{
    static S: obfstr2::lazy::OnceLock<obfstr2::types::buffer::HeapBuffer<{ty}, {len}>> =
        obfstr2::lazy::OnceLock::new();
    S.call_once(|| obfstr2::{macro_prefix}{level}!({array_lit})).as_ptr()
}}
"#
            );
        } else {
            let _ = write!(
                code,
                r#"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {func}(out_buf: *mut {ty}, buf_len: usize) -> i32 {{
    if out_buf.is_null() || buf_len < {len} {{
        return -1;
    }}
    let tmp = obfstr2::{macro_prefix}{level}!({array_lit});
    unsafe {{
        core::ptr::copy_nonoverlapping(
            tmp.as_ptr().cast::<u8>(),
            out_buf.cast::<u8>(),
            {len} * core::mem::size_of::<{ty}>(),
        );
    }}
    0
}}
"#
            );
        }
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_level_zero_uses_little_endian_obfbytes() {
        let (_, _, lazy) = slice2fn(&[0x12u8, 0x34, 0xff], 0, false);
        assert!(!lazy);
        let (code, _, _) = slice2fn(&[0x1234u16, 0xabcd], 0, true);
        assert!(code.contains("obfstr::obfbytes!(let raw = &[0x34,0x12,0xcd,0xab];);"));
        assert!(code.contains("from_le_bytes"));
        assert!(!code.contains("obfstr2::w0!"));

        let (stack_code, _, _) = slice2fn(&[0x0123_4567_89AB_CDEFu64], 0, false);
        assert!(
            stack_code.contains(
                "obfstr::obfbytes!(let raw = &[0xef,0xcd,0xab,0x89,0x67,0x45,0x23,0x1];);"
            )
        );
        assert!(stack_code.contains("out_buf.add(idx).write(u64::from_le_bytes(bytes));"));
    }
}
