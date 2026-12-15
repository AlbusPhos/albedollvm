// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_rules_phi.rs

//
// 场景：规则匹配（substr / subb64 / subarr / exclude）与 PHI 分支引用，
// 配合 `verify` 确认混淆后的 IR 合法。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [slice_obfuscation]
        enabled = true
        other_pct = 0
        other_level = 1

        [[slice_obfuscation.rules]]
        name = "InternalSecretKey"
        min_len = 24
        max_len = 256
        substr = ["sk-live-", "sk-test-"]
        regex = 'sk-(?:live|test)-[0-9a-zA-Z]{16,64}'
        exclude = false
        level = 3

        [[slice_obfuscation.rules]]
        name = "BearerB64Rule"
        subb64 = ["QmVhcmVyIA=="] # "Bearer "
        level = 2

        [[slice_obfuscation.rules]]
        name = "ExcludeDummyKey"
        subarr = [0x73, 0x6b, 0x2d, 0x6c, 0x69, 0x76, 0x65, 0x2d, 0x30, 0x30] # "sk-live-00"
        exclude = true
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "bytes.ll", "so,verify", toml);

    assert!(
        logs.contains("发现 4 个待混淆常量数组"),
        "候选常量数量不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("常量数组混淆完成：成功替换 6 处指令引用，彻底抹除 3 个明文全局常量。"),
        "替换统计不匹配，日志:\n{logs}"
    );

    assert!(!ir.contains("sk-live-0123456789abcdef1234"));
    assert!(!ir.contains("Bearer phi-branch-alpha!"));
    assert!(!ir.contains("Bearer phi-branch-bravo!"));
    assert!(!ir.contains("@secret_key ="));
    assert!(!ir.contains("@phi_secret_a ="));
    assert!(!ir.contains("@phi_secret_b ="));

    assert!(ir.contains("@shared_secret ="));
    assert!(!ir.contains("ret ptr @shared_secret"));

    assert!(ir.contains("sk-live-0023456789abcdef1234"));
    assert!(ir.contains("ret ptr @excluded_key"));
    assert!(ir.contains("sk-live-mutable-0123456789ab"));
    assert!(
        ir.contains(r#"@safe_str = private unnamed_addr constant [12 x i8] c"hello world\00""#)
    );
}
