// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rs2ir/allocator.rs

//! 临时 IR 工程的分配器依赖与 `lib.rs` 头部模板（`talc` / `libc` 为 `no_std`，`std` 为常规头部）。

use crate::utils::conf::rust_toolchain::{Allocator, RustToolchainConfig};

// 直接依赖 lib-unknown-sys，避免 lib-unknown facade 的默认特性进入临时 crate。
pub(super) const DEFAULT_DEP: &str = r#"
obfstr2 = { version = "0.8.1", features = ["force_heap"] }
obfstr = "0.4.6"
lib-unknown-sys = { version = "0.8.1", default-features = false, features = ["sys-unix", "sys-win", "sys-auto-open", "sys-cache-64", "io"] }
"#;

/// 生成分配器相关的依赖、`lib.rs` 头部与锁缓存标签。
pub(super) fn build_allocator_parts(
    tc_cfg: &RustToolchainConfig,
) -> (String, String, &'static str) {
    match tc_cfg.allocator() {
        Allocator::Talc => {
            let heap_size = tc_cfg.talc_heap_size();
            let deps = format!("{DEFAULT_DEP}\ntalc = \"5.1.1\"\nspinning_top = \"0.3\"");
            let header = format!(
                r#"#![no_std]
#![cfg(not(test))]
extern crate alloc;
use core::panic::PanicInfo;
use spinning_top::RawSpinlock;
use talc::{{DefaultBinning, TalcLock, min_first_heap_size, source::Claim}};
const __TALC_HEAP_SIZE: usize = min_first_heap_size::<DefaultBinning>() + {heap_size};
#[global_allocator]
static __GLOBAL_ALLOCATOR: TalcLock<RawSpinlock, Claim> = TalcLock::new(unsafe {{
    static mut __INITIAL_HEAP: [u8; __TALC_HEAP_SIZE] = [0; __TALC_HEAP_SIZE];
    Claim::array(&raw mut __INITIAL_HEAP)
}});
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {{
    loop {{}}
}}
"#
            );
            (deps, header, "talc")
        }
        Allocator::Libc => {
            let deps = format!("{DEFAULT_DEP}\nlibc_alloc = \"1.0\"");
            let header = r#"#![no_std]
#![cfg(not(test))]
extern crate alloc;
use core::panic::PanicInfo;
#[global_allocator]
static __GLOBAL_ALLOCATOR: libc_alloc::LibcAlloc = libc_alloc::LibcAlloc;
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
"#
            .to_owned();
            (deps, header, "libc")
        }
        Allocator::Std => {
            let deps = DEFAULT_DEP.to_owned();
            let header = r#"#![cfg(not(test))]
extern crate alloc;
"#
            .to_owned();
            (deps, header, "std")
        }
    }
}
