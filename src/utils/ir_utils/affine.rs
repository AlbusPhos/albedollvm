// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/affine.rs

//! 模 `2^n` 仿射编码的纯整数运算：密钥、模逆与截断密钥派生。

use lib_unknown::rand::core::random;

/// 当前实现支持的标量整数最大位宽（`i128` 的密钥与模逆使用 `u128`）。
pub(crate) const MAX_AFFINE_BIT_WIDTH: u32 = 128;

/// 模 `2^width` 位掩码。
#[inline]
pub(crate) fn width_mask(width: u32) -> u128 {
    if width >= 128 {
        u128::MAX
    } else {
        (1u128 << width) - 1
    }
}

#[inline]
pub(crate) fn mod_add(a: u128, b: u128, width: u32) -> u128 {
    a.wrapping_add(b) & width_mask(width)
}

#[inline]
pub(crate) fn mod_sub(a: u128, b: u128, width: u32) -> u128 {
    a.wrapping_sub(b) & width_mask(width)
}

#[inline]
pub(crate) fn mod_mul(a: u128, b: u128, width: u32) -> u128 {
    a.wrapping_mul(b) & width_mask(width)
}

#[inline]
pub(crate) fn mod_neg(a: u128, width: u32) -> u128 {
    a.wrapping_neg() & width_mask(width)
}

/// 计算奇数 `a` 在模 `2^width` 下的乘法逆元（Newton/Hensel 迭代）。
pub(crate) fn mod_inverse_odd(a: u128, width: u32) -> u128 {
    debug_assert!((1..=MAX_AFFINE_BIT_WIDTH).contains(&width));
    debug_assert_eq!(a & 1, 1, "只有奇数在模 2^n 下存在乘法逆元");
    let mut x = 1u128;
    let mut bits = 1u32;
    while bits < width {
        bits = (bits * 2).min(width);
        let mask = width_mask(bits);
        x = x.wrapping_mul(2u128.wrapping_sub(a.wrapping_mul(x))) & mask;
    }
    x & width_mask(width)
}

/// 拼出 128 位随机数（`lib-unknown-rand` 只保证 64 位标量接口）。
fn random_u128() -> u128 {
    ((random::<u64>() as u128) << 64) | random::<u64>() as u128
}

/// 仿射编码密钥 `E(x) = a*x + b (mod 2^width)`，其中 `a` 为奇数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct AffineKey {
    pub a: u128,
    pub b: u128,
    pub a_inv: u128,
}

impl AffineKey {
    /// 显式参数构造密钥；测试与固定密钥场景使用。
    pub(crate) fn new(a: u128, b: u128, width: u32) -> Self {
        let mask = width_mask(width);
        let a = a & mask;
        let b = b & mask;
        debug_assert_eq!(a & 1, 1);
        Self {
            a,
            b,
            a_inv: mod_inverse_odd(a, width),
        }
    }

    /// 随机生成非恒等密钥（`a` 为奇数且 `(a,b) != (1,0)`）。
    pub(crate) fn random(width: u32) -> Self {
        let mask = width_mask(width);
        loop {
            let a = (random_u128() & mask) | 1;
            let b = random_u128() & mask;
            if a != 1 || b != 0 {
                return Self {
                    a,
                    b,
                    a_inv: mod_inverse_odd(a, width),
                };
            }
        }
    }

    /// 编码常量 `c`。
    #[inline]
    pub(crate) fn encode_const(self, c: u128, width: u32) -> u128 {
        mod_add(mod_mul(self.a, c, width), self.b, width)
    }

    /// 解码值 `u`。
    #[inline]
    pub(crate) fn decode_value(self, u: u128, width: u32) -> u128 {
        mod_mul(self.a_inv, mod_sub(u, self.b, width), width)
    }

    /// 从本密钥到输出密钥的线性比例 `a_out * a_in^-1`。
    #[inline]
    pub(crate) fn ratio_to(self, out: Self, width: u32) -> u128 {
        mod_mul(out.a, self.a_inv, width)
    }

    /// 截断到更小位宽时派生低位兼容密钥：
    /// `a_m = a_n mod 2^m`, `b_m = b_n mod 2^m`。
    pub(crate) fn truncated(self, target_width: u32) -> Self {
        let mask = width_mask(target_width);
        Self {
            a: self.a & mask,
            b: self.b & mask,
            a_inv: self.a_inv & mask,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_inverse_is_correct_across_widths() {
        for width in [2u32, 3, 8, 16, 31, 32, 63, 64, 65, 96, 127, 128] {
            for raw in [
                1u128,
                3,
                5,
                7,
                9,
                0x1234_5679,
                0x9e37_79b9,
                0xffff_ffff_ffff_ffff,
                0x1234_5678_9abc_def1_0fed_cba9_8765_4323,
                u128::MAX,
            ] {
                let a = (raw & width_mask(width)) | 1;
                let inv = mod_inverse_odd(a, width);
                assert_eq!(mod_mul(a, inv, width), 1, "width={width} a={a:#x}");
            }
        }
    }

    #[test]
    fn encode_decode_roundtrip() {
        for width in [2u32, 8, 16, 32, 64, 65, 128] {
            let mask = width_mask(width);
            for (a, b) in [
                (3u128, 0u128),
                (5, 7),
                (0x1234_5679, 0x9abc_def0),
                (
                    0x1234_5678_9abc_def1_0fed_cba9_8765_4323,
                    0xfedc_ba98_7654_3211,
                ),
                (mask, mask),
            ] {
                let key = AffineKey::new(a, b, width);
                for x in [0u128, 1, 2, 0x55, mask, mask >> 1] {
                    let x = x & mask;
                    let u = key.encode_const(x, width);
                    assert_eq!(key.decode_value(u, width), x, "width={width}");
                }
            }
        }
    }

    #[test]
    fn rekey_and_trunc_formulas() {
        for width in [8u32, 16, 32, 64, 65, 128] {
            let k1 = AffineKey::new(0x1357, 0x2468, width);
            let k2 = AffineKey::new(0x9bdf, 0xace0, width);
            let mask = width_mask(width);
            for x in [0u128, 1, 0x5a, mask, mask >> 2] {
                let x = x & mask;
                let u1 = k1.encode_const(x, width);
                let p = k1.ratio_to(k2, width);
                let u2 = mod_add(
                    mod_mul(p, u1, width),
                    mod_sub(k2.b, mod_mul(p, k1.b, width), width),
                    width,
                );
                assert_eq!(u2, k2.encode_const(x, width), "rekey width={width}");

                for target_width in [2u32, 4, 8].into_iter().filter(|w| *w < width) {
                    let tmask = width_mask(target_width);
                    let x_low = x & tmask;
                    let kt = k1.truncated(target_width);
                    let u_trunc = u1 & tmask;
                    assert_eq!(
                        u_trunc,
                        kt.encode_const(x_low, target_width),
                        "trunc width={width}->{target_width}"
                    );
                }
            }
        }
    }

    #[test]
    fn random_key_is_nontrivial_and_odd() {
        for width in [8u32, 32, 64, 128] {
            for _ in 0..32 {
                let key = AffineKey::random(width);
                assert_eq!(key.a & 1, 1);
                assert_ne!((key.a, key.b), (1, 0));
                assert_eq!(mod_mul(key.a, key.a_inv, width), 1);
            }
        }
    }
}
