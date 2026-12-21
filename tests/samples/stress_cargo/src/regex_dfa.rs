// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::submit;
use anyhow::{Result, ensure};
use obfstr::obfstr;
use regex::{Regex, RegexSet};
use std::hint::black_box;
use std::io::{Cursor, Read};

pub async fn test_unicode_regex_dfa_switch() -> Result<()> {
    let set = RegexSet::new(black_box([
        r"^[\p{Han}]{2,8}-[0-9]{4}$",
        r"^[a-zA-Z_][a-zA-Z0-9_]*::[a-zA-Z0-9_]+$",
        r"^(?:25[0-5]|2[0-4]\d|[01]?\d\d?)\.(?:25[0-5]|2[0-4]\d|[01]?\d\d?)\.(?:25[0-5]|2[0-4]\d|[01]?\d\d?)\.(?:25[0-5]|2[0-4]\d|[01]?\d\d?)$",
        r"^\p{Greek}+\s+\p{Cyrillic}+$",
    ]))?;

    let m0: Vec<usize> = set.matches("混淆检测-2026").into_iter().collect();
    let m1: Vec<usize> = set.matches("stress_cargo::regex_dfa").into_iter().collect();
    let m2: Vec<usize> = set.matches(obfstr!("192.168.1.254")).into_iter().collect();
    let m3: Vec<usize> = set.matches(black_box("Αλφα Привет")).into_iter().collect();

    ensure!(m0 == vec![0]);
    ensure!(m1 == vec![1]);
    ensure!(m2 == vec![2]);
    ensure!(m3 == vec![3]);

    let re = Regex::new(r"(?P<lang>\p{Han}+)\((?P<ver>\d+\.\d+)\)")?;
    let caps = re
        .captures("编译器版本: 徽标(21.1)")
        .ok_or_else(|| anyhow::anyhow!("Regex capture failed"))?;
    ensure!(&caps["lang"] == "徽标");
    ensure!(&caps["ver"] == "21.1");
    Ok(())
}
submit!(test_unicode_regex_dfa_switch);

pub async fn test_zstd_streaming_chunked_io() -> Result<()> {
    let original: Vec<u8> = (0..65_536_u32)
        .flat_map(|i| i.wrapping_mul(2654435761).to_le_bytes())
        .collect();

    // 使用 std::io::Read 流式编码器，每次仅读取 17 字节（非对齐奇数窗口）
    let mut encoder = zstd::stream::read::Encoder::new(Cursor::new(black_box(&original)), 3)?;
    let mut compressed = Vec::new();
    let mut odd_buf = [0_u8; 17];
    loop {
        let n = encoder.read(&mut odd_buf)?;
        if n == 0 {
            break;
        }
        compressed.extend_from_slice(&odd_buf[..n]);
    }

    // 使用 std::io::Read 流式解码器，每次仅读取 23 字节
    let mut decoder = zstd::stream::read::Decoder::new(Cursor::new(&compressed))?;
    let mut restored = Vec::new();
    let mut decode_buf = [0_u8; 23];
    loop {
        let n = decoder.read(&mut decode_buf)?;
        if n == 0 {
            break;
        }
        restored.extend_from_slice(&decode_buf[..n]);
    }

    ensure!(
        restored == original,
        "Zstd odd-chunk streaming I/O corrupted payload"
    );
    Ok(())
}
submit!(test_zstd_streaming_chunked_io);
