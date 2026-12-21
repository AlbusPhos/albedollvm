// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/demo_cargo/src/main.rs

//! `SliceObfuscation` 的效果验证 demo：只包含命中混淆规则的密钥及其运行期解密断言。
//!
//! Pass 是否破坏程序语义由公共压测样例 `tests/samples/stress_cargo` 验证。

use std::hint::black_box;

#[inline(never)]
fn check_so() {
    let secret = black_box("Bearer sk-live-so-e2e-0123456789abcdef");
    assert_eq!(secret.len(), 38, "SliceObfuscation 破坏了字符串长度！");
    assert!(
        secret.starts_with("Bearer "),
        "SliceObfuscation 运行时解密前缀错误！"
    );
    assert!(
        secret.ends_with("-so-e2e-0123456789abcdef"),
        "SliceObfuscation 运行时解密后缀错误！"
    );
    assert_eq!(
        &secret.as_bytes()[7..15],
        b"sk-live-",
        "SliceObfuscation 运行时解密核心内容错误！"
    );
    println!("[OK] SliceObfuscation 运行时惰性解密自检通过: secret={secret}");
}

fn main() {
    check_so();
}
