// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/demo_cargo/src/main.rs

//! `AffineEncoding` 的效果验证 demo：仿射编码替换后运行期语义保持正确。

use std::hint::black_box;

#[inline(never)]
fn arith(x: u32, y: u32) -> u32 {
    let a = x.wrapping_add(y);
    let b = a.wrapping_sub(y.wrapping_mul(3));
    let c = b.wrapping_mul(0x9E37_79B9);
    let d = x.wrapping_mul(y);
    let e = 0u32.wrapping_sub(c);
    let f = !e;
    let g = f << 5;
    let h = g >> 3;
    let i = if a == b { c } else { d };
    let j = if a != b { i } else { g };
    let k = (a & y) | (b ^ 0x55AA);
    let l = a.wrapping_add(j.wrapping_add(k).wrapping_add(h));
    black_box(l)
}

fn arith_ref(x: u32, y: u32) -> u32 {
    let a = x.wrapping_add(y);
    let b = a.wrapping_sub(y.wrapping_mul(3));
    let c = b.wrapping_mul(0x9E37_79B9);
    let d = x.wrapping_mul(y);
    let e = 0u32.wrapping_sub(c);
    let f = !e;
    let g = f << 5;
    let h = g >> 3;
    let i = if a == b { c } else { d };
    let j = if a != b { i } else { g };
    let k = (a & y) | (b ^ 0x55AA);
    a.wrapping_add(j.wrapping_add(k).wrapping_add(h))
}

#[inline(never)]
fn loop_ops(n: u32) -> u32 {
    let mut acc = 7u32;
    for i in 0..n {
        let a = acc.wrapping_add(i.wrapping_mul(5));
        let b = a.wrapping_sub(acc);
        acc = if b == i { a } else { b.wrapping_add(1) };
    }
    black_box(acc)
}

fn loop_ops_ref(n: u32) -> u32 {
    let mut acc = 7u32;
    for i in 0..n {
        let a = acc.wrapping_add(i.wrapping_mul(5));
        let b = a.wrapping_sub(acc);
        acc = if b == i { a } else { b.wrapping_add(1) };
    }
    acc
}

#[inline(never)]
fn match_ops(x: u32) -> u32 {
    let r = match x % 7 {
        0 => x.wrapping_mul(2).wrapping_add(1),
        1 => x.wrapping_mul(3).wrapping_sub(2),
        2 => (x << 5) ^ 0xABCD,
        3 => (x >> 2) | 0x100,
        4 => x.wrapping_mul(x),
        5 => 0xDEAD_BEEF ^ x,
        _ => x.wrapping_add(0xCAFE),
    };
    black_box(r)
}

fn match_ops_ref(x: u32) -> u32 {
    match x % 7 {
        0 => x.wrapping_mul(2).wrapping_add(1),
        1 => x.wrapping_mul(3).wrapping_sub(2),
        2 => (x << 5) ^ 0xABCD,
        3 => (x >> 2) | 0x100,
        4 => x.wrapping_mul(x),
        5 => 0xDEAD_BEEF ^ x,
        _ => x.wrapping_add(0xCAFE),
    }
}

#[inline(never)]
fn byte_ops(a: u8, b: u8) -> u8 {
    let x = a.wrapping_add(b);
    let y = x.wrapping_sub(a);
    let z = y.wrapping_mul(3);
    let w = if x == y { z } else { z.wrapping_add(1) };
    black_box(w)
}

fn byte_ops_ref(a: u8, b: u8) -> u8 {
    let x = a.wrapping_add(b);
    let y = x.wrapping_sub(a);
    let z = y.wrapping_mul(3);
    if x == y { z } else { z.wrapping_add(1) }
}

#[inline(never)]
fn wide_ops(x: u64) -> u32 {
    let t = x as u32;
    let a = t.wrapping_mul(7).wrapping_add(13);
    let b = (x >> 17) as u32;
    let c = if a == b { a.wrapping_sub(b) } else { a.wrapping_add(b) };
    black_box(c)
}

fn wide_ops_ref(x: u64) -> u32 {
    let t = x as u32;
    let a = t.wrapping_mul(7).wrapping_add(13);
    let b = (x >> 17) as u32;
    if a == b { a.wrapping_sub(b) } else { a.wrapping_add(b) }
}

#[inline(never)]
fn mixed_div_cmp(x: u32, y: u32) -> u32 {
    let q = x / (y | 1);
    let r = x % (y | 3);
    let s = if (x as i32) < (y as i32) { q.wrapping_add(r) } else { q.wrapping_sub(r) };
    black_box(s)
}

fn mixed_div_cmp_ref(x: u32, y: u32) -> u32 {
    let q = x / (y | 1);
    let r = x % (y | 3);
    if (x as i32) < (y as i32) { q.wrapping_add(r) } else { q.wrapping_sub(r) }
}

fn main() {
    for (x, y) in [
        (0u32, 0u32),
        (1, 1),
        (42, 7),
        (0x1234_5678, 0x9ABC_DEF0),
        (u32::MAX, 1),
        (u32::MAX, u32::MAX),
        (0x8000_0000, 0x7FFF_FFFF),
    ] {
        assert_eq!(arith(x, y), arith_ref(x, y), "arith({x}, {y}) 语义被破坏");
        assert_eq!(
            mixed_div_cmp(x, y),
            mixed_div_cmp_ref(x, y),
            "mixed_div_cmp({x}, {y}) 语义被破坏"
        );
    }
    for n in [0u32, 1, 5, 17, 100] {
        assert_eq!(loop_ops(n), loop_ops_ref(n), "loop_ops({n}) 语义被破坏");
    }
    for x in [0u32, 1, 7, 42, 1000, u32::MAX, 0x1234_5678] {
        assert_eq!(match_ops(x), match_ops_ref(x), "match_ops({x}) 语义被破坏");
    }
    for (a, b) in [(0u8, 0u8), (1, 1), (7, 9), (255, 254), (128, 128)] {
        assert_eq!(byte_ops(a, b), byte_ops_ref(a, b), "byte_ops({a}, {b}) 语义被破坏");
    }
    for x in [0u64, 1, 0x1234_5678_9ABC_DEF0, u64::MAX, 0x8000_0000_0000_0000] {
        assert_eq!(wide_ops(x), wide_ops_ref(x), "wide_ops({x}) 语义被破坏");
    }
    println!("[OK] AffineEncoding 语义自检通过");
}
