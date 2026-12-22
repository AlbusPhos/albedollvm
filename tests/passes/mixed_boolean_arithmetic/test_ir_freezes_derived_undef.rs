// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_freezes_derived_undef.rs

//
// 场景：PHI 等指令产生的派生 undef 无法被 LLVMIsUndef 识别，MBA 展开会多次使用
// 操作数；除整数/浮点/全局地址/空指针等叶子常量外，其余操作数（含向量/聚合常量、
// ConstantExpr、派生 undef/poison）均无条件 freeze，避免重复求值导致误编译。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 100
        inst_pct = 100
        min_bitwidth = 8
    "#;

    let (ir, _logs) = common::run_opt(
        "mixed_boolean_arithmetic",
        "derived_undef.ll",
        "mba,verify",
        toml,
    );

    assert!(
        ir.contains("mba.freeze.a = freeze i32 %p"),
        "派生 undef 所在 PHI 结果必须先 freeze:\n{ir}"
    );
    assert!(
        ir.contains("mba.add.")
            && !ir
                .lines()
                .any(|line| line.contains("mba.add.") && line.contains("%p")),
        "MBA 展开只能使用冻结后的 SSA 值:\n{ir}"
    );
}
