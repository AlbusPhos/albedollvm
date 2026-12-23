// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_unreachable_block.rs

//
// 场景：不可达块先删除再平坦化；可达 PHI 中来自死块的入边被重建；
// 块地址被 blockaddress 取用时无法删除，整函数跳过。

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
        dispatch = "xoshiro"
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_flattening",
        "unreachable_block.ll",
        "cff,verify",
        toml,
    );

    assert!(logs.contains("删除"), "应输出不可达块删除日志:\n{logs}");
    assert!(
        logs.contains("blockaddress"),
        "应输出地址取用跳过日志:\n{logs}"
    );

    let dead_intra = func_region(&ir, "dead_intra");
    assert!(
        dead_intra.contains("cff.loopEntry"),
        "删除不可达块后应被平坦化:\n{dead_intra}"
    );
    assert!(
        !dead_intra.contains("add i32 %v, 1"),
        "不可达块应已删除:\n{dead_intra}"
    );

    let dead_to_phi = func_region(&ir, "dead_to_phi");
    assert!(
        dead_to_phi.contains("cff.loopEntry"),
        "删除不可达块后应被平坦化:\n{dead_to_phi}"
    );

    let dead_addr = func_region(&ir, "dead_addr");
    assert!(
        !dead_addr.contains("cff.loopEntry"),
        "块地址被取用的函数应跳过:\n{dead_addr}"
    );
}
