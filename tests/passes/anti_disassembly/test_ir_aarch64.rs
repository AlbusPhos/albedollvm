// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_aarch64.rs
//
// 验证 AArch64 目标不再被跳过：rs2ir 使用 aarch64 目标编译模板并内联注入。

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
        target = "aarch64-unknown-linux-gnu"

        [anti_disassembly]
        enabled = true
        other_pct = 100
        insert_count_max = 0
        insert_pct = 100
        asm_count = 1
        asm_garbage = 8
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "anti_aarch64.ll", "ad,verify", toml);
    assert!(
        !logs.contains("不支持 anti-disassembly 注入"),
        "AArch64 目标不应再被跳过:\n{logs}"
    );
    assert!(
        logs.contains("已向 1 个函数注入 1 处 anti-disassembly 模板"),
        "AArch64 模板注入数量不符合预期:\n{logs}"
    );
    assert!(
        ir.contains("target triple = \"aarch64-unknown-linux-gnu\""),
        "输出应保留 AArch64 目标三元组:\n{ir}"
    );

    let target = func_region(&ir, "target_fn");
    assert!(
        target.contains("asm sideeffect"),
        "AArch64 目标函数应被内联 anti-disassembly 汇编:\n{target}"
    );
    assert!(
        target.contains(".inst"),
        "AArch64 模板应包含内联汇编花指令:\n{target}"
    );
    assert!(
        !target.contains("inteldialect"),
        "AArch64 内联汇编不应带 x86 的 inteldialect 属性:\n{target}"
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
        !ir.contains("__ollvm_anti_"),
        "内联后不应残留模板函数或调用:\n{ir}"
    );
}
