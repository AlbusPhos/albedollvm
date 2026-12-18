// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/demo_cargo/src/main.rs

//! `MixedBooleanArithmetic` 的效果验证 demo：纯 MBA 替换后运行期语义保持正确。

use std::hint::black_box;

#[inline(never)]
fn ops(x: u32, y: u32) -> u32 {
    let a = x.wrapping_add(y);
    let b = a.wrapping_sub(y);
    let c = b ^ 0x9E37_79B9;
    let d = c & y;
    let e = d | a;
    let f = e.wrapping_add(17);
    let g = u32::from(f == 42) + u32::from(f != 0);
    black_box(g.wrapping_add(f))
}

fn ops_ref(x: u32, y: u32) -> u32 {
    let a = x.wrapping_add(y);
    let b = a.wrapping_sub(y);
    let c = b ^ 0x9E37_79B9;
    let d = c & y;
    let e = d | a;
    let f = e.wrapping_add(17);
    let g = u32::from(f == 42) + u32::from(f != 0);
    g.wrapping_add(f)
}

#[inline(never)]
fn loop_ops(n: u32) -> u32 {
    let mut acc = 0u32;
    for i in 0..n {
        acc = (acc ^ i.wrapping_add(3)).wrapping_sub(i);
    }
    acc
}

fn loop_ops_ref(n: u32) -> u32 {
    let mut acc = 0u32;
    for i in 0..n {
        acc = (acc ^ i.wrapping_add(3)).wrapping_sub(i);
    }
    acc
}

#[inline(never)]
fn byte_ops(a: u8, b: u8) -> u8 {
    let x = a.wrapping_add(b);
    let y = x.wrapping_sub(a);
    let z = y ^ b;
    let w = z & a;
    let v = w | b;
    v.wrapping_add(u8::from(x == y))
}

fn main() {
    for (x, y) in [
        (0u32, 0u32),
        (1, 1),
        (42, 7),
        (0x1234_5678, 0x9ABC_DEF0),
        (u32::MAX, 1),
        (u32::MAX, u32::MAX),
    ] {
        assert_eq!(ops(x, y), ops_ref(x, y), "ops({x}, {y}) 语义被破坏");
    }
    for n in [0u32, 1, 5, 17, 100] {
        assert_eq!(loop_ops(n), loop_ops_ref(n), "loop_ops({n}) 语义被破坏");
    }
    for (a, b) in [(0u8, 0u8), (1, 1), (7, 9), (255, 254), (128, 128)] {
        let expect = {
            let x = a.wrapping_add(b);
            let y = x.wrapping_sub(a);
            let z = y ^ b;
            let w = z & a;
            let v = w | b;
            v.wrapping_add(u8::from(x == y))
        };
        assert_eq!(byte_ops(a, b), expect, "byte_ops({a}, {b}) 语义被破坏");
    }
    println!("[OK] MixedBooleanArithmetic 语义自检通过");
}
