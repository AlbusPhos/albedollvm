// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_ir_weak_constexpr.rs

//
// 场景：`ptrtoint (ptr @sym to i64)` 常量表达式必须重建为运行期 ptrtoint，
// 且死 ConstantExpr 引用对应的声明保留、不触发 RAFW。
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

    let (ir, logs) = common::run_opt("resolve_declare", "weak_constexpr.ll", "rd,verify", toml);

    // `ptrtoint (ptr @sym to i64)` 必须被重建为运行期 ptrtoint。
    assert!(
        logs.contains("指令级重写 1 处引用，彻底移除 0 个外部声明，保留 1 个声明"),
        "extern_weak ConstantExpr 未被重建，日志:\n{logs}"
    );
    assert!(
        logs.contains("failure=ReturnNull"),
        "extern_weak 应使用 ReturnNull 失败策略，日志:\n{logs}"
    );
    assert!(
        ir.contains("ptrtoint ptr %sym_ptr to i64"),
        "应生成基于解析结果的运行期 ptrtoint:\n{ir}"
    );
    assert!(!ir.contains("llvm.trap"), "弱符号探测不应插入 trap:\n{ir}");
    // 只剩 LLVMContext 中的「死 ConstantExpr」引用时，不能对 GlobalValue 做
    // `LLVMReplaceAllUsesWith`（会破坏常量唯一化表，导致 ThinLTO 摘要阶段崩溃），
    // 因此保留原声明；它已无任何活引用，不会产生动态导入。
    assert!(
        ir.contains("declare extern_weak void @pthread_atfork"),
        "声明应被保留:\n{ir}"
    );
}
