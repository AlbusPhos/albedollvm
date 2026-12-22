// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/demo_cargo/src/main.rs

//! `ControlFlowEntanglement` 的效果验证 demo：长直线块、循环、match 与递归的运行期
//! 语义自检（与单表达式参考实现逐值比对）。

use std::hint::black_box;

/// 长直线块：多阶段中间变量在组合流水线中形成多条无条件边，供 CFE 谓词守卫改写。
#[inline(never)]
fn straight(x: u32) -> u32 {
    let a = x.wrapping_add(1);
    let b = a.wrapping_mul(3);
    let c = b ^ 0x1234_5678;
    let d = c << 2;
    let e = d >> 1;
    let f = e & 0xFFFF;
    let g = f | 16;
    let h = g.wrapping_sub(7);
    let i = h.wrapping_mul(h);
    let j = if i > 100 { i } else { x };
    j.wrapping_add(i)
}

fn straight_ref(x: u32) -> u32 {
    let h = ((((x.wrapping_add(1).wrapping_mul(3) ^ 0x1234_5678) << 2) >> 1) & 0xFFFF | 16)
        .wrapping_sub(7);
    let i = h.wrapping_mul(h);
    (if i > 100 { i } else { x }).wrapping_add(i)
}

/// 循环累加：循环体内无条件边被谓词守卫或 twin 改写后，PHI 前驱必须正确更新。
#[inline(never)]
fn loopy(n: u32) -> u32 {
    let mut acc = 0u32;
    for i in 0..n {
        let a = acc.wrapping_add(i);
        let b = a.wrapping_mul(31);
        let c = b ^ 0x9E37_79B1;
        let d = c << 3;
        acc = d.wrapping_add(i.wrapping_add(1));
        black_box(acc);
    }
    acc
}

#[inline(never)]
fn classify(x: u32) -> u32 {
    // 多臂 match 产生 switch/condbr 网络，CFE 的 trampoline/守卫改写不得破坏分发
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
fn fib(n: u32) -> u32 {
    if n < 2 {
        return n;
    }
    // 展开的中间变量链，为组合流水线提供多个无条件边站点
    let a = fib(n - 1);
    let b = fib(n - 2);
    let c = a.wrapping_add(b);
    let d = c ^ 0x55AA;
    let e = d.wrapping_mul(1);
    e.wrapping_add(0)
}

fn main() {
    for x in [0u32, 1, 5, 42, 1000, u32::MAX, 0x1234_5678] {
        assert_eq!(straight(x), straight_ref(x), "straight({x}) 语义被破坏");
    }
    for n in [0u32, 1, 3, 17, 100] {
        // loopy 的期望值由同式但无 black_box 的独立循环给出
        let mut expect = 0u32;
        for i in 0..n {
            let a = expect.wrapping_add(i);
            let d = (a.wrapping_mul(31) ^ 0x9E37_79B1) << 3;
            expect = d.wrapping_add(i.wrapping_add(1));
        }
        assert_eq!(loopy(n), expect, "loopy({n}) 语义被破坏");
    }
    for x in 0..70u32 {
        let expect = match x % 7 {
            0 => x.wrapping_mul(2).wrapping_add(1),
            1 => x.wrapping_mul(3).wrapping_sub(2),
            2 => (x << 5) ^ 0xABCD,
            3 => (x >> 2) | 0x100,
            4 => x.wrapping_mul(x),
            5 => 0xDEAD_BEEF ^ x,
            _ => x.wrapping_add(0xCAFE),
        };
        assert_eq!(classify(x), expect, "classify({x}) 语义被破坏");
    }
    // fib(2) = (fib(1) + fib(0)) ^ 0x55AA = 1 ^ 0x55AA；fib(3) = (fib(2) + fib(1)) ^ 0x55AA
    assert_eq!(fib(2), 0x55AB, "fib(2) 语义被破坏");
    assert_eq!(fib(3), 0x55AC ^ 0x55AA, "fib(3) 语义被破坏");
    assert_eq!(
        fib(12),
        fib(11).wrapping_add(fib(10)) ^ 0x55AA,
        "fib(12) 递推被破坏"
    );
    println!("[OK] ControlFlowEntanglement 语义自检通过");
}
