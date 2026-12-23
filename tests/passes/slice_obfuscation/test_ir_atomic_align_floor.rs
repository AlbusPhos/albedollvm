// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_atomic_align_floor.rs

//
// 场景：atomic i32 的 align 不得降到类型大小以下。level 2 Lazy 堆只保证
// 1 字节对齐，无法覆盖 align 4，整段常量必须保持原样。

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
        "atomic_align_floor.ll",
        "so,verify",
        toml,
    );

    assert!(
        logs.contains("对齐不足以覆盖"),
        "原子访问对齐高于 Lazy 缓冲区时应放弃该常量，日志：\n{logs}"
    );
    assert!(
        ir.contains("sk-live-0123456"),
        "无法保证原子对齐时明文必须保留：\n{ir}"
    );
    for needle in [
        "load atomic i32, ptr @arr acquire, align 4",
        "atomicrmw add ptr @arr, i32 1 monotonic, align 4",
        "cmpxchg ptr @arr, i32 0, i32 1 monotonic monotonic, align 4",
    ] {
        assert!(
            ir.contains(needle),
            "原子访问不得被降到 align 1，应保留 `{needle}`：\n{ir}"
        );
    }
}
