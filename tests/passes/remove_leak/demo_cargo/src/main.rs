// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/demo_cargo/src/main.rs

//! `RemoveLeak` 的效果验证 demo：只包含敏感字符串 / 源码路径擦除断言。
//!
//! Pass 是否破坏程序语义由公共压测样例 `tests/samples/stress_cargo` 验证。

use std::hint::black_box;

#[inline(never)]
fn check_leak() {
    let secret = black_box("Bearer sk-live-0123456789abcdefABCDEF");
    assert_eq!(secret.len(), 37, "RemoveLeak 破坏了字符串常量长度！");
    assert!(
        secret.starts_with("Bearer "),
        "RemoveLeak 破坏了非敏感前缀！"
    );
    assert!(!secret.contains("sk-live-"), "敏感密钥 sk-live- 未被擦除！");

    let src_file = black_box(file!());
    assert!(
        !src_file.contains("main.rs"),
        "源码路径 src/main.rs 未被擦除！"
    );

    let rustc_path = black_box(
        "/rustc/0123456789abcdef0123456789abcdef01234567/library/core/src/fake.rs",
    );
    assert_eq!(
        rustc_path.len(),
        72,
        "RemoveLeak 破坏了 RustcLibrary 路径长度！"
    );
    assert!(
        !rustc_path.contains("/library/"),
        "内置 RustcLibrary 规则未擦除 /rustc 路径！"
    );
    println!(
        "[OK] RemoveLeak 内存自检通过: secret={secret}, file={src_file}, rustc={rustc_path}"
    );
}

fn main() {
    check_leak();
}
