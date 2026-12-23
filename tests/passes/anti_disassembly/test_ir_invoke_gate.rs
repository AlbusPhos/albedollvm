// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_invoke_gate.rs

#![cfg(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64"))]

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let needle = format!("@{name}(");
    let hit = ir
        .find(&needle)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let start = ir[..hit].rfind("define ").expect("函数名之前应存在 define");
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
        insert_count_max = 3
        insert_pct = 100
        asm_count = 1
        asm_garbage = 8
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "anti_invoke.ll", "ad,verify", toml);
    assert!(
        logs.contains("已向 4 个函数注入 11 处 anti-disassembly 模板"),
        "日志注入数量不符合预期:\n{logs}"
    );
    assert!(
        !logs.contains("已跳过整函数"),
        "invoke 入口不应触发整函数跳过:\n{logs}"
    );

    // 入口块以 invoke 终结：入口注入位于 invoke 之前。
    let entry_fn = func_region(&ir, "invoke_entry_fn");
    let entry_asm = entry_fn
        .find("asm sideeffect")
        .expect("invoke 入口函数应注入汇编");
    let entry_invoke = entry_fn
        .find("invoke void @may_unwind()")
        .expect("存在 invoke 终结符");
    assert!(
        entry_asm < entry_invoke,
        "入口注入应位于 invoke 之前:\n{entry_fn}"
    );

    // 非入口块以 invoke 终结：中间注入位于 middle 块终结符之前。
    let middle_fn = func_region(&ir, "invoke_middle_fn");
    let middle_label = middle_fn.find("middle:").expect("存在 middle 基本块标签");
    let middle_invoke = middle_fn
        .find("invoke void @may_unwind()")
        .expect("middle 块存在 invoke 终结符");
    assert!(
        middle_fn[middle_label..middle_invoke].contains("asm sideeffect"),
        "middle 块应在 invoke 之前注入汇编:\n{middle_fn}"
    );
    assert_eq!(
        middle_fn.matches("asm sideeffect").count(),
        3,
        "入口 + middle + ok 共 3 处注入（含入口）:\n{middle_fn}"
    );

    // musttail 中间块允许注入，但必须位于 musttail 调用之前、与 ret 保持相邻。
    let musttail_fn = func_region(&ir, "musttail_middle_fn");
    assert_eq!(
        musttail_fn.matches("asm sideeffect").count(),
        2,
        "musttail_middle_fn 应注入入口与 tail 块:\n{musttail_fn}"
    );
    let tail_label = musttail_fn.find("tail:").expect("存在 tail 标签");
    let musttail_call = musttail_fn
        .find("musttail call i32 @sink")
        .expect("存在 musttail 调用");
    assert!(
        musttail_fn[tail_label..musttail_call].contains("asm sideeffect"),
        "tail 块应在 musttail 调用之前注入:\n{musttail_fn}"
    );

    // 以 br 终结的 landingpad 块允许在 landingpad 之后注入。
    let lpad_br_fn = func_region(&ir, "landingpad_br_fn");
    let lp_start = lpad_br_fn.find("lp:").expect("存在 lp 块");
    let lp = &lpad_br_fn[lp_start..];
    let lp_end = lp.find("handler:").unwrap_or(lp.len());
    let lp = &lp[..lp_end];
    let landingpad_pos = lp.find("landingpad").expect("lp 块应保留 landingpad");
    let asm_pos = lp.find("asm sideeffect").expect("lp 块应允许注入");
    assert!(
        asm_pos > landingpad_pos,
        "注入必须位于 landingpad 之后:\n{lp}"
    );
}
