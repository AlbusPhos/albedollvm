// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/demo_cargo/src/runtime.rs

//! `ResolveDeclare` 两个 demo 共用的运行期自检。
//!
//! 堆分配、格式化输出、阻塞线程、定时器与 Tokio 事件循环都依赖被动态解析的 libc
//! 符号；任何解析桩 / 跳板 ABI 错误都会在这里直接崩溃，以此确认导入表变小并不是
//! 链接失败或程序退化留下的空壳。

pub async fn self_check() {
    let values: Vec<u64> = (0..10_000u64).map(|i| i.wrapping_mul(2_654_435_761)).collect();
    let expected = values.iter().sum::<u64>();
    let summed = tokio::task::spawn_blocking(move || values.into_iter().sum::<u64>())
        .await
        .expect("spawn_blocking task failed");
    assert_eq!(summed, expected, "阻塞线程 / 堆分配结果不一致");

    tokio::time::sleep(std::time::Duration::from_millis(1)).await;

    let handle = tokio::spawn(async {
        tokio::task::yield_now().await;
        42
    });
    assert_eq!(handle.await.expect("spawned task failed"), 42);

    println!("[OK] ResolveDeclare 运行期自检通过");
}
