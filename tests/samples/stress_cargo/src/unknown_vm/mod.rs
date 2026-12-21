// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/samples/stress_cargo/src/unknown_vm/mod.rs

// 内嵌的沙箱字节码 VM（来自 lib-unknown-vm 的基础实现），作为压测负载使用。

pub mod ffi;
pub mod mem;
pub mod opcode;
pub mod reg;
pub mod vm;

pub type Result<T> = core::result::Result<T, &'static str>;
