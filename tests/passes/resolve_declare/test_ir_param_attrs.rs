// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_ir_param_attrs.rs

//
// 场景：参数上的类型属性处理。
// - byval / sret / byref 必须逐属性转发到跳板内的转发调用；
// - preallocated / inalloca 无法安全转发，必须拒绝跳板并保留原声明。
//
// IR 样本与 rs2ir 目标固定为 x86_64-unknown-linux-gnu，仅在 Linux 上运行。

#![cfg(all(target_os = "linux", not(albedollvm_wsl2)))]

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-unknown-linux-gnu"

        [resolve_declare]
        enabled = true
        other_level = 1
        other_pct = 100
    "#;

    let (ir, logs) = common::run_opt("resolve_declare", "param_attrs.ll", "rd,verify", toml);

    assert!(
        logs.contains("原地跳板 3 个"),
        "byval/sret/byref 声明应走跳板路径，日志:\n{logs}"
    );
    assert!(
        logs.contains("保留 2 个声明"),
        "preallocated/inalloca 声明应保留，日志:\n{logs}"
    );

    // 类型属性被逐属性转发到调用点（而不是只转发同 kind 的枚举属性）。
    assert!(
        ir.contains("tail call void %sym_ptr(ptr byval(%struct.S) %p)"),
        "byval 应转发到调用点:\n{ir}"
    );
    assert!(
        ir.contains("tail call void %sym_ptr(ptr sret(%struct.S) %out"),
        "sret 应转发到调用点:\n{ir}"
    );
    assert!(
        ir.contains("tail call i64 %sym_ptr(ptr byref(%struct.S)"),
        "byref 应转发到调用点:\n{ir}"
    );

    // 不可转发的类型属性：拒绝跳板，原声明与属性保持原样。
    assert!(
        ir.contains("declare ptr @malloc(i64, ptr preallocated(i32))"),
        "preallocated 声明应保留:\n{ir}"
    );
    assert!(
        ir.contains("declare ptr @calloc(ptr inalloca(%struct.S))"),
        "inalloca 声明应保留:\n{ir}"
    );
    assert!(
        !ir.contains("define internal ptr @malloc("),
        "preallocated 参数不得转为跳板:\n{ir}"
    );
    assert!(
        !ir.contains("define internal ptr @calloc("),
        "inalloca 参数不得转为跳板:\n{ir}"
    );
}
