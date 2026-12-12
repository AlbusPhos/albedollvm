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

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub async fn test_inline_asm_constraints() -> Result<()> {
    let mut x = black_box(0x1122_3344_5566_7788_u64);
    let y = black_box(0x8877_6655_4433_2211_u64);
    let out: u64;

    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::asm!(
        "xor {x}, {y}",
        "rol {x}, 13",
        "lea {out}, [{x} + {y}*4 + 0x55]",
        x = inout(reg) x,
        y = in(reg) y,
        out = lateout(reg) out,
        options(pure, nomem, nostack),
        );
    }

    #[cfg(target_arch = "aarch64")]
    unsafe {
        std::arch::asm!(
        "eor {x}, {x}, {y}",
        "ror {x}, {x}, #51",
        "add {out}, {x}, {y}, lsl #2",
        "add {out}, {out}, #0x55",
        x = inout(reg) x,
        y = in(reg) y,
        out = lateout(reg) out,
        options(pure, nomem, nostack),
        );
    }

    let exp_x = (0x1122_3344_5566_7788_u64 ^ y).rotate_left(13);
    let exp_out = exp_x.wrapping_add(y.wrapping_mul(4)).wrapping_add(0x55);
    ensure!(x == exp_x, "Inline asm inout register corrupted");
    ensure!(out == exp_out, "Inline asm lateout register corrupted");
    Ok(())
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
submit!(test_inline_asm_constraints);
