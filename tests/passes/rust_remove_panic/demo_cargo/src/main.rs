// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/demo_cargo/src/main.rs

//! `RustRemovePanic` 的效果验证 demo：只包含触发 panic 的入口。
//!
//! Pass 是否破坏程序语义由公共压测样例 `tests/samples/stress_cargo` 验证。

use std::hint::black_box;

fn main() {
    // 越界访问触发 bounds check panic；Pass 生效时进程应按配置退出码终止且不输出 panic 文本
    let arr = black_box([10u32, 20, 30]);
    println!("Unreachable: {}", arr[black_box(99)]);
}
