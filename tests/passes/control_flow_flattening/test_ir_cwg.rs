// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_cwg.rs

//
// 场景：达到 15 基本块门槛时权重强制 Cwg64，确认对应 helper 全家桶被链接与调用。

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
        other_pct = 0
        splitmix64_weight = 0
        xoshiro_weight = 0
        cwg_weight = 100

        [[target_func.rules]]
        func = "many_blocks"
        passes = { control_flow_flattening = {} }
        exclude = false

        [[target_func.rules]]
        func = "loopy"
        passes = { control_flow_flattening = {
            splitmix64_weight = 0,
            xoshiro_weight = 100,
            cwg_weight = 0,
        } }
        exclude = false
    "#;

    let (ir, logs) = common::run_opt("control_flow_flattening", "cff_cwg.ll", "cff,verify", toml);
    assert!(logs.contains("Cwg64"), "logs:\n{logs}");
    assert!(
        ir.contains("_llvm_cff_cwg_init"),
        "应链接 Cwg init helper:\n{ir}"
    );
    assert!(
        ir.contains("_llvm_cff_cwg_peek"),
        "应链接 Cwg peek helper:\n{ir}"
    );
    assert!(
        ir.contains("_llvm_cff_cwg_consume"),
        "应链接 Cwg consume helper:\n{ir}"
    );
    assert!(
        ir.contains("_llvm_cff_xoshiro_peek"),
        "同模块另一函数应链接 Xoshiro helper:\n{ir}"
    );
    assert!(
        !ir.contains("_llvm_cff_splitmix64_peek"),
        "不应链接未使用的 helper:\n{ir}"
    );
    let many = func_region(&ir, "many_blocks");
    assert!(
        many.contains("cff.loopEntry"),
        "many_blocks 应被平坦化:\n{many}"
    );
    assert!(
        many.contains("_llvm_cff_cwg_peek"),
        "many_blocks 应调用 Cwg helper:\n{many}"
    );
    assert!(
        !many.contains("phi i32"),
        "many_blocks 内不应残留 PHI:\n{many}"
    );
    let loopy = func_region(&ir, "loopy");
    assert!(
        loopy.contains("cff.loopEntry"),
        "loopy 应被平坦化:\n{loopy}"
    );
    assert!(
        loopy.contains("_llvm_cff_xoshiro_peek"),
        "loopy 应调用 Xoshiro helper:\n{loopy}"
    );
}
