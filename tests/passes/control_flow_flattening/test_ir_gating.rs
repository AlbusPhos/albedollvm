// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_gating.rs

//
// 场景：`choose` 的原生 switch case 数超过 max_native_switch_cases 整函数跳过；
// `loopy` 命中 target_func 排除规则跳过；`small` 因单块跳过；`eh_func` 作为 EH 岛
// 正常平坦化并链接 `_llvm_cff_` helper。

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
        max_native_switch_cases = 2
        dispatch = "xoshiro"

        [[target_func.rules]]
        func = "loopy"
        passes = { control_flow_flattening = {} }
        exclude = true
    "#;

    let (ir, logs) = common::run_opt("control_flow_flattening", "cff.ll", "cff,verify", toml);
    assert!(
        logs.contains("switch case 数"),
        "应输出 switch 超限跳过日志:\n{logs}"
    );
    assert!(logs.contains("排除规则"), "应输出排除规则跳过日志:\n{logs}");
    let loopy = func_region(&ir, "loopy");
    assert!(
        !loopy.contains("cff.loopEntry"),
        "排除函数不应被平坦化:\n{loopy}"
    );
    let choose = func_region(&ir, "choose");
    assert!(
        !choose.contains("cff.loopEntry"),
        "switch 超限函数不应被平坦化:\n{choose}"
    );
    assert!(
        ir.contains("_llvm_cff_"),
        "EH 函数被平坦化时应链接 helper:\n{ir}"
    );
    let eh = func_region(&ir, "eh_func");
    assert!(eh.contains("cff.loopEntry"), "EH 函数应被平坦化:\n{eh}");
}
