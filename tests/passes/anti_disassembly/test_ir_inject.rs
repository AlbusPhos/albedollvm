// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_inject.rs

// AntiDisassembly 仅支持 x86 / x86_64；在 arm64 等宿主上 rs2ir 会按 OLLVM_TEST_TARGET
// 生成空模板，无法验证注入效果，因此仅在 x86 系宿主运行本用例。
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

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
        target = "x86_64-unknown-linux-gnu"

        [anti_disassembly]
        enabled = true
        other_pct = 0
        insert_count_max = 0
        insert_pct = 100
        asm_count = 1
        asm_garbage = 8

        [[target_func.rules]]
        func = "target_fn"
        passes = { anti_disassembly = {} }

        [[target_func.rules]]
        func = "musttail_fn"
        passes = { anti_disassembly = {} }
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "anti.ll", "ad,verify", toml);
    assert!(logs.contains("AntiDisassembly"), "logs:\n{logs}");
    assert!(
        logs.contains("已向 2 个函数注入 2 处 anti-disassembly 模板"),
        "logs:\n{logs}"
    );

    let target = func_region(&ir, "target_fn");
    assert!(
        target.contains("asm sideeffect"),
        "目标函数应被内联 anti-disassembly 汇编:\n{target}"
    );
    let asm_pos = target.find("asm sideeffect").expect("存在入口注入汇编");
    let first_op = target
        .find("add i32 %x, 1")
        .expect("存在目标函数首条业务指令");
    assert!(
        asm_pos < first_op,
        "入口注入应位于入口块首条业务指令之前:\n{target}"
    );
    assert!(
        target.contains("inteldialect"),
        "目标函数应保留 Intel 方言属性:\n{target}"
    );
    assert!(
        !ir.contains("__ollvm_anti_"),
        "内联后不应残留模板函数或调用:\n{ir}"
    );

    let excluded = func_region(&ir, "excluded_fn");
    assert!(
        !excluded.contains("asm sideeffect"),
        "未选择函数不应注入:\n{excluded}"
    );
    let musttail = func_region(&ir, "musttail_fn");
    let asm_pos = musttail
        .find("asm sideeffect")
        .expect("musttail 入口应允许注入:\n{musttail}");
    let add_pos = musttail.find("add i32 %x, 1").expect("存在入口业务指令");
    let musttail_pos = musttail
        .find("musttail call i32 @sink")
        .expect("存在 musttail 调用");
    assert!(
        asm_pos < add_pos && add_pos < musttail_pos,
        "入口注入应位于 musttail 调用之前:\n{musttail}"
    );
    assert!(
        !musttail[musttail_pos..].contains("asm sideeffect"),
        "musttail 调用与 ret 之间不应插入普通调用:\n{musttail}"
    );
}
