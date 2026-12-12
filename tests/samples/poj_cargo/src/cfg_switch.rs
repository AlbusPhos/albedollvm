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

#[inline(never)]
const fn vm_step_machine(program: &[u8], mut acc: u64) -> u64 {
    let mut pc = 0usize;
    let mut step_budget = 0usize;

    'dispatch: while pc < program.len() && black_box(step_budget) < 256 {
        step_budget += 1;
        let op = program[pc];
        pc += 1;

        let delta = match black_box(op) {
            0 => 1,
            1 => acc.rotate_left(3) ^ 0x11,
            2 => acc.wrapping_add(black_box(0x22)),
            3 => acc.wrapping_sub(0x33),
            4 => acc ^ (pc as u64).wrapping_mul(0x9E37),
            5 => {
                if acc & 1 == 0 {
                    pc = pc.saturating_add(1);
                    7
                } else {
                    13
                }
            }
            6 => acc >> 2,
            7 => (acc & 0xFFFF).wrapping_mul(31),
            8..=12 => (op as u64) * 17,
            13 => {
                acc ^= 0xCAFE;
                continue 'dispatch;
            }
            14 => break 'dispatch,
            0x7F => acc.swap_bytes(),
            0xFE => acc.rotate_right(11) ^ 0x55AA_55AA_55AA_55AA,
            _ => op as u64 ^ 0x5A,
        };

        acc = acc.wrapping_add(delta);
    }
    acc
}

pub async fn test_switch_jump_table_and_phi() -> Result<()> {
    const BYTECODE: [u8; 19] = [
        0, 1, 2, 5, 99, 3, 4, 6, 7, 8, 10, 12, 13, 0x7F, 0xFE, 200, 14, 1, 2,
    ];
    const SEED: u64 = 0x1234_5678_9ABC_DEF0;
    const EXPECTED: u64 = vm_step_machine(&black_box(BYTECODE), SEED);

    let r1 = vm_step_machine(black_box(black_box(&BYTECODE)), black_box(SEED));
    let r2 = vm_step_machine(black_box(&BYTECODE), black_box(SEED));
    ensure!(r1 == r2, "Non-deterministic switch CFG execution");
    ensure!(
        r1 == EXPECTED,
        "Switch jump table / PHI corrupted: {r1:#x} != {EXPECTED:#x}"
    );
    Ok(())
}
submit!(test_switch_jump_table_and_phi);
