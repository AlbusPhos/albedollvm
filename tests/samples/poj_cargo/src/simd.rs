// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::submit;
use anyhow::{Result, ensure};
use pulp::{Arch, Simd, WithSimd};

struct AffineF64Kernel<'a> {
    data: &'a mut [f64],
    scale: f64,
    bias: f64,
}

impl<'a> WithSimd for AffineF64Kernel<'a> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) -> Self::Output {
        let (head, tail) = S::as_mut_simd_f64s(self.data);
        let v_scale = simd.splat_f64s(self.scale);
        let v_bias = simd.splat_f64s(self.bias);

        for vec in head {
            // vec = (vec * scale + bias) - scale
            let prod = simd.mul_f64s(*vec, v_scale);
            let added = simd.add_f64s(prod, v_bias);
            *vec = simd.sub_f64s(added, v_scale);
        }

        for x in tail {
            *x = (*x * self.scale + self.bias) - self.scale;
        }
    }
}

#[pulp::with_simd(pulp_u32_vector_mix = Arch::new())]
#[inline(always)]
fn u32_vector_mix_impl<S: Simd>(simd: S, data: &mut [u32], key: u32) {
    let (head, tail) = S::as_mut_simd_u32s(data);
    let v_key = simd.splat_u32s(key);

    for vec in head {
        let sum = simd.add_u32s(*vec, v_key);
        *vec = simd.xor_u32s(sum, v_key);
    }

    for x in tail {
        *x = x.wrapping_add(key) ^ key;
    }
}

pub async fn test_pulp_simd_dispatch() -> Result<()> {
    let arch = Arch::new();
    const LEN: usize = 1003; // 故意使用非对齐长度，强制同时触发 SIMD head 与标量 tail

    let mut f64_buf: Vec<f64> = (0..LEN).map(|i| (i as f64) * 0.5 - 125.0).collect();
    let expected_f64: Vec<f64> = f64_buf.iter().map(|&x| (x * 3.25 + 7.5) - 3.25).collect();

    arch.dispatch(AffineF64Kernel {
        data: &mut f64_buf,
        scale: 3.25,
        bias: 7.5,
    });

    for (idx, (&actual, &exp)) in f64_buf.iter().zip(expected_f64.iter()).enumerate() {
        ensure!(
            actual.to_bits() == exp.to_bits(),
            "pulp f64 WithSimd mismatch at index {idx}: {actual} != {exp}"
        );
    }

    let mut u32_buf: Vec<u32> = (0..LEN as u32)
        .map(|i| i.wrapping_mul(0x9E37_79B9))
        .collect();
    let key = 0xA5A5_5A5A_u32;
    let expected_u32: Vec<u32> = u32_buf.iter().map(|&x| x.wrapping_add(key) ^ key).collect();

    pulp_u32_vector_mix(&mut u32_buf, key);
    ensure!(
        u32_buf == expected_u32,
        "pulp u32 with_simd integer vector arithmetic corrupted"
    );

    let mut auto_buf: Vec<f64> = (0..LEN).map(|i| i as f64).collect();
    arch.dispatch(|| {
        for x in &mut auto_buf {
            *x = *x * 2.0 + 1.0;
        }
    });
    for (i, &val) in auto_buf.iter().enumerate() {
        ensure!(
            val == (i as f64) * 2.0 + 1.0,
            "pulp autovec dispatch mismatch at index {i}"
        );
    }

    Ok(())
}
submit!(test_pulp_simd_dispatch);
