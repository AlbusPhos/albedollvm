// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_total_switch_cases.rs

//
// 场景：逐 switch 上限之外还有函数级 case 总量预算；总量超限时整函数跳过，
// 未超限的其它函数照常平坦化。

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
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [control_flow_flattening]
        enabled = true
        other_pct = 100
        max_native_switch_cases = 2048
        max_total_switch_cases = 2
        dispatch = "splitmix64"
    "#;

    let (ir, logs) = common::run_opt("control_flow_flattening", "cff.ll", "cff,verify", toml);
    assert!(
        logs.contains("switch case 总数"),
        "应输出函数级 case 预算跳过日志:\n{logs}"
    );
    let choose = func_region(&ir, "choose");
    assert!(
        !choose.contains("cff.loopEntry"),
        "case 总量超限的函数不应被平坦化:\n{choose}"
    );
    let loopy = func_region(&ir, "loopy");
    assert!(
        loopy.contains("cff.loopEntry"),
        "无 switch 的函数应照常平坦化:\n{loopy}"
    );
}
