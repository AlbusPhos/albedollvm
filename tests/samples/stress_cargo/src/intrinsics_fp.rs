// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::submit;
use anyhow::{Result, ensure};
use std::hint::black_box;

pub async fn test_i128_and_llvm_intrinsics() -> Result<()> {
    const A: u128 = 0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3211;
    const B: u128 = 0x0000_0000_0000_0003_0000_0000_0000_0007;
    const EXPECTED_PROD: u128 = A.wrapping_mul(B); // 0x048D_159E_26AF_37C2_F809_1A2B_3C4D_5E77

    let a = black_box(A);
    let b = black_box(B);

    let prod = a.wrapping_mul(b);
    let quot = a / b;
    let rem = a % b;
    ensure!(quot.wrapping_mul(b).wrapping_add(rem) == a);
    ensure!(
        prod == EXPECTED_PROD,
        "u128 __multi3 product mismatch: {prod:#x} != {EXPECTED_PROD:#x}"
    );

    // 触发 llvm.fshl / llvm.ctlz / llvm.ctpop
    let rot = a.rotate_left(37).rotate_right(37);
    ensure!(rot == a);
    ensure!(black_box(0x00F0_0000_u32).leading_zeros() == 8);
    ensure!(black_box(0xA5A5_5A5A_u32).count_ones() == 16);

    let (ov_val, overflowed) = black_box(u64::MAX - 5).overflowing_add(black_box(10));
    ensure!(overflowed && ov_val == 4);
    Ok(())
}
submit!(test_i128_and_llvm_intrinsics);

pub async fn test_float_special_values() -> Result<()> {
    let nan = black_box(f64::NAN);
    let pos_zero = black_box(0.0_f64);
    let neg_zero = black_box(-0.0_f64);
    let inf = black_box(f64::INFINITY);
    let subnormal = black_box(f64::MIN_POSITIVE / 1024.0);

    // NaN 无序比较语义（fcmp une / oeq）
    ensure!(nan != nan);
    ensure!(!(nan == nan));
    ensure!(!(nan < 0.0) && !(nan > 0.0));

    // +0.0 与 -0.0 数值相等但位模式不同
    ensure!(pos_zero == neg_zero);
    ensure!(pos_zero.to_bits() != neg_zero.to_bits());
    ensure!((1.0 / neg_zero).is_infinite() && (1.0 / neg_zero).is_sign_negative());

    // Inf 与次正规数精度
    ensure!((inf - inf).is_nan());
    ensure!(subnormal > 0.0 && subnormal.is_subnormal());
    Ok(())
}
submit!(test_float_special_values);
