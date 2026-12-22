// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/demo_cargo_nostartfiles/src/main.rs

//! `ResolveDeclare` 严格零导入 demo：配合 `-nostartfiles` 提供自定义 `_start`。
//!
//! 测试 harness 传入 `-nostartfiles` 构建，入口 `_start` 始终存在；
//! 仅应在 Linux + `-nostartfiles` 下构建，否则会与 crt1.o 的 `_start` 冲突。

#[path = "../../demo_cargo/src/runtime.rs"]
mod runtime;

/// `-nostartfiles` 会移除 crtbegin.o 提供的 `__dso_handle`，这里补一个。
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
pub static mut __dso_handle: *mut u8 = core::ptr::null_mut();

/// 普通 Rust `_start` 会按“调用者已压入返回地址”的 ABI 生成序言，而内核进入
/// `_start` 时 `rsp % 16 == 0`，会导致后续 `movaps` 对齐崩溃；这里必须使用
/// naked 函数并手动对齐后再调用 rustc 生成的 C `main`。
#[cfg(target_os = "linux")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start() -> ! {
    core::arch::naked_asm!(
        "xor ebp, ebp",
        "mov edi, dword ptr [rsp]", // argc
        "lea rsi, [rsp + 8]",       // argv
        "and rsp, -16",
        "call main",
        "mov edi, eax",
        "mov eax, 60", // SYS_exit
        "syscall",
        "ud2",
    )
}

#[tokio::main]
async fn main() {
    runtime::self_check().await;
}
