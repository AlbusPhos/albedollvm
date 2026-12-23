// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_element_atomic_memcpy.rs

//
// 场景：llvm.memcpy.element.unordered.atomic 的 align 属性不能删除。
// level 2 Lazy 堆只有 1 字节对齐，无法满足元素大小 4，整段常量必须保持原样。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [slice_obfuscation]
        enabled = true
        stack_budget = 0
        other_pct = 100
        other_level = 2
    "#;

    let (ir, logs) = common::run_opt(
        "slice_obfuscation",
        "element_atomic_memcpy.ll",
        "so,verify",
        toml,
    );

    assert!(
        logs.contains("对齐不足以覆盖"),
        "元素大小高于 Lazy 对齐时应放弃该常量，日志：\n{logs}"
    );
    assert!(
        ir.contains("sk-live-0123456"),
        "无法满足 align 时明文必须保留：\n{ir}"
    );
    assert!(
        ir.contains("ptr align 4 @arr"),
        "element atomic memcpy 的源 align 属性必须原样保留：\n{ir}"
    );
    assert!(
        !logs.contains("发现 1 个待混淆常量数组"),
        "不满足对齐的常量不应进入改写，日志：\n{logs}"
    );
}
