// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/instruction_substitute/test_ir_edge_forms.rs

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, header: &str, name: &str) -> &'a str {
    let marker = format!("define {header} @{name}(");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

#[test]
fn run() {
    let toml = r#"
        [instruction_substitute]
        enabled = true
        other_pct = 100
        inst_pct = 0
        const_pct = 100
    "#;

    let (ir, _logs) = common::run_opt("instruction_substitute", "edge.ll", "is,verify", toml);

    let phi_loop = func_region(&ir, "i32", "phi_loop");
    assert!(
        !phi_loop.contains("phi i32 [ 0, %entry ]"),
        "PHI 入边常量应被分裂:\n{phi_loop}"
    );
    assert!(
        phi_loop.contains("is.c."),
        "PHI 入边应生成常数拆分指令:\n{phi_loop}"
    );

    let gep_array = func_region(&ir, "i64", "gep_array");
    assert!(
        !gep_array.contains("getelementptr [4 x i64], ptr %p, i64 0, i64 2"),
        "数组索引常量应被分裂:\n{gep_array}"
    );
    assert!(
        gep_array.contains("is.c."),
        "gep_array 应含拆分指令:\n{gep_array}"
    );

    let gep_struct = func_region(&ir, "i32", "gep_struct");
    assert!(
        gep_struct.contains(", i32 1\n") || gep_struct.contains(", i32 1"),
        "结构体字段索引必须保持常量 1:\n{gep_struct}"
    );
    assert!(
        !gep_struct.contains("i32 %is.c."),
        "结构体字段索引不得被替换为非常量:\n{gep_struct}"
    );

    let switch_user = func_region(&ir, "i32", "switch_user");
    assert!(
        !switch_user.contains("is.c."),
        "switch 操作数不应分裂:\n{switch_user}"
    );

    let alloca_user = func_region(&ir, "i32", "alloca_user");
    assert!(
        !alloca_user.contains("is.c."),
        "alloca 数组长度常量不应分裂:\n{alloca_user}"
    );

    let intrinsic_user = func_region(&ir, "i32", "intrinsic_user");
    assert!(
        !intrinsic_user.contains("is.c."),
        "内建函数调用实参不应分裂:\n{intrinsic_user}"
    );

    let call_user = func_region(&ir, "void", "call_user");
    assert!(
        call_user.contains("is.c."),
        "普通直接调用实参常量应被分裂:\n{call_user}"
    );

    let musttail = func_region(&ir, "i32", "musttail_call");
    assert!(
        !musttail.contains("is.c."),
        "musttail 调用实参不应被分裂:\n{musttail}"
    );
    assert!(
        musttail.contains("musttail call i32 @tail_callee(i32 5)"),
        "musttail 调用应与 ret 保持相邻:\n{musttail}"
    );
}
