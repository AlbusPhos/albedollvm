// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_middle_terminators.rs

//
// 场景：中间块以 `indirectbr` / `callbr` 终结时允许在终结符之前注入模板调用，
// 入口块仍保守拒绝这两类终结符。

#![cfg(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64"))]

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define void @{name}(");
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
        target = "x86_64-unknown-linux-gnu"

        [anti_disassembly]
        enabled = true
        other_pct = 100
        insert_count_max = 10
        insert_pct = 100
        asm_count = 1
        asm_garbage = 8
    "#;

    let (ir, logs) = common::run_opt(
        "anti_disassembly",
        "middle_terminators.ll",
        "ad,verify",
        toml,
    );

    assert!(
        logs.contains("已向 2 个函数注入 8 处 anti-disassembly 模板"),
        "入口与全部安全中间块都应注入:\n{logs}"
    );
    for (name, terminator) in [
        ("indirectbr_middle", "indirectbr ptr %addr"),
        ("callbr_middle", "callbr void asm sideeffect"),
    ] {
        let region = func_region(&ir, name);
        assert_eq!(
            region
                .matches("asm sideeffect alignstack inteldialect")
                .count(),
            4,
            "{name} 应注入入口、dispatch 与两个叶子块共 4 处模板:\n{region}"
        );
        let term_pos = region
            .find(terminator)
            .unwrap_or_else(|| panic!("{name} 缺少终结符 {terminator}:\n{region}"));
        let dispatch_pos = region
            .find("dispatch:")
            .unwrap_or_else(|| panic!("{name} 缺少 dispatch 块:\n{region}"));
        let dispatch = &region[dispatch_pos..term_pos];
        assert!(
            dispatch.contains("call ")
                && dispatch.contains("asm sideeffect alignstack inteldialect"),
            "{name} 的中间注入应位于 dispatch 块终结符之前:\n{dispatch}"
        );
    }
}
