// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/stubs/literal.rs

//! Rust 数组字面量格式化辅助。

use std::fmt::Write as _;

/// 将任意支持位宽的切片统一格式化为 `[0x..,0x..]` 数组字面量。
pub(super) fn to_array_literal<T: std::fmt::LowerHex>(items: &[T]) -> String {
    let mut lit = String::with_capacity(items.len() * 6 + 2);
    lit.push('[');
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            lit.push(',');
        }
        let _ = write!(lit, "0x{item:x}");
    }
    lit.push(']');
    lit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_to_array_literal() {
        assert_eq!(to_array_literal::<u8>(&[]), "[]");
        assert_eq!(to_array_literal(&[0x61u8, 0x62, 0xFF]), "[0x61,0x62,0xff]");
        assert_eq!(to_array_literal(&[0x0041u16, 0x4E2D]), "[0x41,0x4e2d]");
        assert_eq!(to_array_literal(&[0xDEAD_BEEFu32, 1]), "[0xdeadbeef,0x1]");
        assert_eq!(
            to_array_literal(&[0x0123_4567_89AB_CDEFu64]),
            "[0x123456789abcdef]"
        );
        assert_eq!(
            to_array_literal(&[0x0123_4567_89AB_CDEF_0123_4567_89AB_CDEFu128]),
            "[0x123456789abcdef0123456789abcdef]"
        );
    }
}
