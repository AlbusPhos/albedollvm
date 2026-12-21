// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_const_expr.rs

//
// 场景：常量经非零偏移 GEP ConstantExpr 被指令（调用参数 / PHI 入边）间接引用时，
// 必须以运行期解密结果为叶子物化 ConstantExpr，并抹除明文全局常量。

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
        name = "ConstExprSecret"
        min_len = 24
        max_len = 32
        substr = ["sk-live-"]
        level = 0
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "const_expr.ll", "so,verify", toml);

    assert!(
        logs.contains("发现 1 个待混淆常量数组"),
        "应命中常量数组规则，日志：\n{logs}"
    );
    assert!(
        logs.contains("成功替换 3 处指令引用，彻底抹除 1 个明文全局常量。"),
        "ConstantExpr 引用替换统计不匹配，日志：\n{logs}"
    );
    assert!(
        !ir.contains("sk-live-0123456789abcdef"),
        "明文常量不得保留：\n{ir}"
    );
    assert!(
        ir.contains("@secret = internal constant [25 x i8] zeroinitializer"),
        "仅剩失效 ConstantExpr 引用的私有全局常量初始值应被清零：\n{ir}"
    );
    assert!(
        ir.matches("getelementptr inbounds [25 x i8]").count() >= 2,
        "ConstantExpr 应被物化为运行期 GEP 指令：\n{ir}"
    );
}
