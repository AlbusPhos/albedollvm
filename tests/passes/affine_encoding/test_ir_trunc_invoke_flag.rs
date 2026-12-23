// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_trunc_invoke_flag.rs

//
// 场景：poison_refinement_enabled = true 时，invoke 结果定义在终结符上，
// 无法插入编码；trunc nuw 编码失败时必须保留 nuw 标志，且不得记为已修改。
// 成功路径清除 nuw 由 test_ir_poison_refinement 覆盖。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("@{name}(");
    let at = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let start = ir[..at].rfind("\ndefine ").map_or(0, |i| i + 1);
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

#[test]
fn run() {
    let toml = r#"
        [affine_encoding]
        enabled = true
        other_pct = 100
        skip_total_insts = 20000
        max_replaced_insts = 64
        encode_pct = 100
        rekey_pct = 100
        poison_refinement_enabled = true
    "#;

    let (ir, logs) = common::run_opt("affine_encoding", "trunc_invoke_flag.ll", "ae,verify", toml);

    let func = func_region(&ir, "trunc_invoke");
    assert!(
        func.contains("trunc nuw i32 %inv to i16"),
        "invoke 结果编码失败时必须保留 nuw 标志:\n{func}"
    );
    assert!(!func.contains("ae."), "invoke 结果不应进入编码域:\n{func}");
    assert!(
        logs.contains("函数 trunc_invoke 未发生仿射编码"),
        "失败路径未清 flag，不得记为已修改:\n{logs}"
    );
    assert!(
        !logs.contains("完成仿射编码"),
        "没有实际改写时不应输出编码完成日志:\n{logs}"
    );
}
