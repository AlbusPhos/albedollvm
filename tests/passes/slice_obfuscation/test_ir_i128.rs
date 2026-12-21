// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_i128.rs

//
// 场景：`[N x i128]` 在 LLVM 中是 `ConstantArray` 而非 `ConstantDataArray`，
// `width = 128` 规则必须能识别并混淆该常量数组。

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
        name = "I128Key"
        width = 128
        len = 32
        module = "i128"
        level = 0
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "i128.ll", "so,verify", toml);

    assert!(
        logs.contains("发现 1 个待混淆常量数组"),
        "应命中 i128 数组规则，日志：\n{logs}"
    );
    assert!(
        logs.contains("彻底抹除 1 个明文全局常量"),
        "应抹除明文全局常量，日志：\n{logs}"
    );
    assert!(!ir.contains("@key ="));
    assert!(!ir.contains("123456789012345678901234567890"));
    assert!(
        ir.contains("call i32 @_llvm_dqwords_"),
        "应生成 128 位解密调用：\n{ir}"
    );
}
