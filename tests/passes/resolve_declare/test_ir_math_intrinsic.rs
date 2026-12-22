// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_ir_math_intrinsic.rs

//
// 场景：`llvm.*` 数学内建调用提升为普通 libm 声明后，必须走跳板路径。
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
        resolve_math_intrinsics = true

        [[target_func.rules]]
        func = "pow"
        passes = { resolve_declare = { level = 0 } }
    "#;

    let (ir, logs) = common::run_opt("resolve_declare", "math_intrinsic.ll", "rd,verify", toml);

    assert!(
        logs.contains("选中外部声明 pow -> pow")
            && logs.contains("level=0, candidates=1, explicit=true"),
        "target_func 规则应覆盖 pow 的混淆等级为 0，日志:\n{logs}"
    );

    assert!(
        logs.contains("已把 1 处 llvm.* 数学内建调用提升为普通 libm 声明"),
        "llvm.pow 未被提升，日志:\n{logs}"
    );
    assert!(
        logs.contains("原地跳板 1 个"),
        "提升后的 pow 未走跳板路径，日志:\n{logs}"
    );
    assert!(
        ir.contains("define internal double @pow("),
        "应生成 internal pow 跳板:\n{ir}"
    );
    assert!(
        ir.contains("call double @pow(double %base, double %exp)"),
        "内建调用应改为调用 pow 跳板:\n{ir}"
    );
    assert!(
        !ir.contains("call double @llvm.pow.f64(double %base, double %exp)"),
        "不应保留原始 llvm.pow.f64 调用:\n{ir}"
    );
}
