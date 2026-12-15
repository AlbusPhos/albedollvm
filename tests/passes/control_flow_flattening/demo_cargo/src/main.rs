// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/demo_cargo/src/main.rs

//! `ControlFlowFlattening` 效果验证 demo：递归、循环、多臂 match、嵌套条件与
//! 多线程并发调用同一被平坦化函数，验证 PRNG helper 栈上状态的 invocation-local 语义。

use std::hint::black_box;
use std::thread;

#[inline(never)]
fn collatz_steps(mut n: u64) -> u64 {
    let mut steps = 0u64;
    while n != 1 {
        if n % 2 == 0 {
            n /= 2;
        } else {
            n = n * 3 + 1;
        }
        steps += 1;
    }
    steps
}

#[inline(never)]
fn classify(x: i32) -> u32 {
    if x < 0 {
        10
    } else if x < 10 {
        20
    } else if x < 100 {
        30
    } else if x < 1000 {
        40
    } else {
        50
    }
}

#[inline(never)]
fn day_value(x: u32) -> u32 {
    match x {
        0 => 1,
        1 => 2,
        2 => 3,
        3 => 4,
        4 => 5,
        5 => 6,
        6 => 7,
        _ => 99,
    }
}

#[inline(never)]
fn fib(n: u32) -> u32 {
    if n < 2 {
        return n;
    }
    let a = fib(n - 1);
    let b = fib(n - 2);
    a.wrapping_add(b).wrapping_mul(1)
}

#[inline(never)]
fn nested_loops(n: u32) -> u64 {
    let mut total = 0u64;
    for i in 0..n {
        for j in 0..n {
            if i != j {
                total = total.wrapping_add(u64::from(i * j));
            }
            if total > 10_000 {
                return total;
            }
        }
    }
    total
}

#[inline(never)]
fn sum_to(n: u64) -> u64 {
    let mut i = 0u64;
    let mut acc = 0u64;
    while i < n {
        acc = acc.wrapping_add(i);
        i += 1;
    }
    acc
}

fn main() {
    assert_eq!(collatz_steps(black_box(27)), 111);
    assert_eq!(collatz_steps(1), 0);

    assert_eq!(classify(-5), 10);
    assert_eq!(classify(0), 20);
    assert_eq!(classify(50), 30);
    assert_eq!(classify(500), 40);
    assert_eq!(classify(5000), 50);

    for x in 0..70u32 {
        let expected = match x {
            0 => 1,
            1 => 2,
            2 => 3,
            3 => 4,
            4 => 5,
            5 => 6,
            6 => 7,
            _ => 99,
        };
        assert_eq!(day_value(black_box(x)), expected);
    }

    assert_eq!(fib(0), 0);
    assert_eq!(fib(1), 1);
    assert_eq!(fib(10), 55);
    assert_eq!(fib(12), 144);

    assert!(nested_loops(20) > 0);
    assert_eq!(sum_to(1000), 499_500);

    let handles: Vec<_> = (0..4u32)
        .map(|tid| {
            thread::spawn(move || {
                let mut acc = 0u64;
                for i in 0..100u32 {
                    acc = acc.wrapping_add(u64::from(fib(black_box((i + tid) % 12))));
                    acc = acc.wrapping_add(u64::from(day_value(black_box((i + tid) % 7))));
                    if i % 3 == 0 {
                        acc = acc.wrapping_add(collatz_steps(black_box(27 + u64::from(tid))));
                    }
                }
                acc
            })
        })
        .collect();
    let mut total = 0u64;
    for h in handles {
        total = total.wrapping_add(h.join().expect("worker thread panicked"));
    }
    assert!(total != 0);
    println!("[OK] ControlFlowFlattening 语义自检通过");
}
