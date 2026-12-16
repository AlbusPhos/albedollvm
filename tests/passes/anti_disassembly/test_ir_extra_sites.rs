// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_extra_sites.rs

// 注入效果断言依赖 x86 系目标模板，仅在 x86 / x86_64 宿主运行。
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
        insert_count_max = 2
        insert_pct = 100
        asm_count = 1
        asm_garbage = 8

        [[target_func.rules]]
        func = "multi_fn"
        passes = { anti_disassembly = {} }
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "anti_multi.ll", "ad,verify", toml);
    assert!(
        logs.contains("已向 1 个函数注入 3 处 anti-disassembly 模板"),
        "应注入 1 个入口点 + 2 个额外中间点:\n{logs}"
    );

    let target = func_region(&ir, "multi_fn");
    let asm_count = target.matches("asm sideeffect").count();
    assert_eq!(asm_count, 3, "总注入点数量不符合预期:\n{target}");

    let entry_pos = target.find("asm sideeffect").expect("存在入口注入汇编");
    let first_op = target
        .find("icmp eq i32 %x, 0")
        .expect("存在入口块首条业务指令");
    assert!(
        entry_pos < first_op,
        "入口注入应位于入口块首条业务指令之前:\n{target}"
    );
}
