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

static RELOC_TABLE: [&[u8]; 4] = [
    b"alpha-segment-01",
    b"beta-segment-02",
    b"",
    b"delta-segment-04",
];

#[inline(never)]
fn read_shared_literal_a() -> &'static [u8] {
    black_box(b"identical_pool_constant_payload_9981")
}

#[inline(never)]
fn read_shared_literal_b() -> &'static [u8] {
    black_box(b"identical_pool_constant_payload_9981")
}

pub async fn test_const_slice_and_relocation() -> Result<()> {
    let empty_u8: &[u8] = black_box(&[]);
    let empty_u64: &[u64] = black_box(&[]);
    let zst_slice: &[(); 4096] = black_box(&[(); 4096]);
    ensure!(empty_u8.is_empty());
    ensure!(empty_u64.is_empty());
    ensure!(zst_slice.len() == 4096);

    for _ in 0..8 {
        ensure!(read_shared_literal_a() == b"identical_pool_constant_payload_9981");
        ensure!(read_shared_literal_b() == b"identical_pool_constant_payload_9981");
    }

    let table = black_box(&RELOC_TABLE);
    ensure!(table[0] == b"alpha-segment-01");
    ensure!(table[1] == b"beta-segment-02");
    ensure!(table[2].is_empty());
    ensure!(table[3] == b"delta-segment-04");
    Ok(())
}
submit!(test_const_slice_and_relocation);
