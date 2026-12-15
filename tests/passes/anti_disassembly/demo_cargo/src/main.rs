// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/demo_cargo/src/main.rs

//! `AntiDisassembly` 的效果验证 demo：注入反反汇编模板后运行期语义保持正确。

use std::hint::black_box;

#[inline(never)]
fn mix(x: u32) -> u32 {
    let a = x.wrapping_add(17);
    let b = a.wrapping_mul(31);
    let c = b ^ 0x9E37_79B9;
    let d = c.rotate_left(7);
    let e = d.wrapping_add(x.rotate_right(3));
    black_box(e)
}

fn mix_ref(x: u32) -> u32 {
    let a = x.wrapping_add(17);
    let b = a.wrapping_mul(31);
    let c = b ^ 0x9E37_79B9;
    let d = c.rotate_left(7);
    d.wrapping_add(x.rotate_right(3))
}

#[inline(never)]
fn fib(n: u32) -> u32 {
    if n < 2 {
        return n;
    }
    fib(n - 1).wrapping_add(fib(n - 2))
}

fn main() {
    for x in [0u32, 1, 42, 0x1234_5678, u32::MAX] {
        assert_eq!(mix(x), mix_ref(x), "mix({x}) 语义被破坏");
    }
    assert_eq!(fib(10), 55, "fib(10) 语义被破坏");
    println!("[OK] AntiDisassembly 语义自检通过");
}
