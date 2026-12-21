// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/demo_cargo/src/main.rs

//! `ResolveDeclare` 的效果验证 demo（常规 CRT 链接）：纯 Rust + Tokio 的最小工程，
//! 用于断言「除 CRT / 链接器符号外的导入全部被消除」。
//!
//! 导入表是否只减不增、Pass 是否破坏程序语义，由公共压测样例
//! `tests/samples/stress_cargo` 验证。

mod runtime;

#[tokio::main]
async fn main() {
    runtime::self_check().await;
}
