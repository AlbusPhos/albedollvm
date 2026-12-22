// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_ir_failure_policy.rs

//
// 场景：同一 lookup 名的强导入声明与 extern_weak 声明必须按失败策略拆分解析桩。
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

    let (ir, logs) = common::run_opt("resolve_declare", "failure_policy.ll", "rd,verify", toml);

    assert!(
        logs.contains("发现 2 个外部声明，合并为 2 个动态解析桩"),
        "强弱声明应按失败策略拆分为两个解析桩，日志:\n{logs}"
    );
    assert!(
        logs.contains("failure=PrintAndTrap") && logs.contains("failure=ReturnNull"),
        "两种失败策略日志应同时出现，日志:\n{logs}"
    );

    let resolver_defs = ir
        .lines()
        .filter(|line| line.contains("define") && line.contains("@_llvm_resolve_"))
        .count();
    assert_eq!(resolver_defs, 2, "应生成两个独立解析桩定义:\n{ir}");
    assert!(
        !ir.contains("declare ptr @getenv.cold"),
        "强导入声明应被动态解析替换:\n{ir}"
    );
    assert!(
        !ir.contains("declare extern_weak ptr @getenv"),
        "弱函数声明应被动态解析替换:\n{ir}"
    );
    assert!(
        !ir.contains("llvm.trap"),
        "跳板与弱符号路径不应生成 llvm.trap:\n{ir}"
    );
}
