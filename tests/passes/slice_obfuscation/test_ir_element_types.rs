// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_element_types.rs
//
// 场景：浮点元素按同宽整数位模式参与混淆；i1 等不支持的元素位宽被明确拒绝并记录日志。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [slice_obfuscation]
        enabled = true
        stack_budget = 0
        other_pct = 0
        other_level = 1

        [[slice_obfuscation.rules]]
        name = "FloatBitPattern"
        width = 32
        subarr = [0x3f800000]
        level = 2
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "element_types.ll", "so,verify", toml);

    assert!(
        logs.contains("发现 1 个待混淆常量数组"),
        "浮点常量应按位模式命中规则，日志：\n{logs}"
    );
    assert!(
        logs.contains("不支持的元素位宽 i1"),
        "i1 元素应给出明确拒绝日志：\n{logs}"
    );
    assert!(
        ir.contains("_llvm_dwords_"),
        "浮点数组应改写为 32-bit 解密调用：\n{ir}"
    );
    assert!(
        ir.contains("@bits = internal constant [8 x i1]"),
        "不支持的元素类型必须保持不变：\n{ir}"
    );
}
