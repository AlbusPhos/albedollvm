// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_switch_zero.rs

//
// 场景：max_native_switch_cases = 0 表示禁止任何原生 switch，
// 包括没有 case 的 switch 也应整函数跳过。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i32 @{name}(");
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
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [control_flow_flattening]
        enabled = true
        other_pct = 100
        max_native_switch_cases = 0
        dispatch = "splitmix64"
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_flattening",
        "cff_switch_zero.ll",
        "cff,verify",
        toml,
    );
    assert!(
        logs.contains("switch case 数"),
        "应输出 switch 跳过日志:\n{logs}"
    );
    assert!(
        logs.contains("0 表示禁止 switch"),
        "应输出 switch 上限 0 语义:\n{logs}"
    );
    let empty = func_region(&ir, "empty_switch");
    assert!(
        !empty.contains("cff.loopEntry"),
        "空 case switch 在 max_native_switch_cases = 0 时不应平坦化:\n{empty}"
    );
    assert!(
        !ir.contains("_llvm_cff_"),
        "无可平坦化函数时不应链接 helper:\n{ir}"
    );
}
