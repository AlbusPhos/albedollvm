// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_eh_win.rs

//
// 场景：WinEH（catchswitch/catchpad/catchret、cleanuppad/cleanupret）按“岛”处理：
// funclet 区域不改写终结符、不做 switch case；pad 保持块首非 PHI 指令；
// funclet 内不插入 `_llvm_cff_` helper 调用；普通区域照常平坦化；verify 通过。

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

/// 指定块中 pad 指令必须是首条非 PHI 指令。
fn assert_pad_first(region: &str, label: &str, pad: &str) {
    let block = region
        .split_once(&format!("\n{label}:"))
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| panic!("缺少块 {label}:\n{region}"));
    let before = block.split(pad).next().unwrap_or("");
    for line in before.lines() {
        let line = line.trim();
        assert!(
            line.is_empty() || line.starts_with(';') || line.starts_with('%'),
            "块 {label} 的 {pad} 之前出现非 PHI 指令: {line}\n{region}"
        );
    }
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
        dispatch = "splitmix64"
    "#;

    let (ir, logs) = common::run_opt("control_flow_flattening", "eh_win.ll", "cff,verify", toml);

    for name in ["catch_demo", "cleanup_chain", "catchswitch_phi"] {
        assert!(
            func_region(&ir, name).contains("cff.loopEntry"),
            "{name} 应被平坦化:\n{ir}"
        );
        assert!(
            !logs.contains(&format!("函数 {name} 跳过")),
            "{name} 不应被跳过:\n{logs}"
        );
    }

    let catch_demo = func_region(&ir, "catch_demo");
    assert_pad_first(catch_demo, "cs", "catchswitch");
    assert_pad_first(catch_demo, "catch", "catchpad");
    assert_pad_first(catch_demo, "cl", "cleanuppad");
    assert!(
        catch_demo.contains("catchret from %cp to label %ok"),
        "catchret 应保留:\n{catch_demo}"
    );
    assert!(
        catch_demo.contains("cleanupret from %clp unwind to caller"),
        "cleanupret 应保留:\n{catch_demo}"
    );
    let switch_list = catch_demo
        .split_once("switch i32")
        .map(|(_, rest)| rest.split(']').next().unwrap_or(""))
        .unwrap_or("");
    for label in ["cs", "catch", "cl", "c1", "c2"] {
        assert!(
            !switch_list.contains(&format!("label %{label}")),
            "funclet 块 {label} 不应成为 switch case:\n{catch_demo}"
        );
    }
    assert!(
        catch_demo.contains("unwind label %cs"),
        "invoke 的 unwind 边应直连原 pad:\n{catch_demo}"
    );
    let funclet_region = catch_demo
        .split_once("\ncs:")
        .map(|(_, rest)| rest.split("cff.first").next().unwrap_or(rest))
        .unwrap_or("");
    assert!(
        !funclet_region.contains("_llvm_cff_"),
        "funclet 内不应插入 helper 调用:\n{funclet_region}"
    );

    let cleanup_chain = func_region(&ir, "cleanup_chain");
    assert_pad_first(cleanup_chain, "cl1", "cleanuppad");
    assert_pad_first(cleanup_chain, "cl2", "cleanuppad");
    assert!(
        cleanup_chain.contains("cleanupret from %p1 unwind label %cl2"),
        "cleanupret 的 unwind 边应直连下一个 pad:\n{cleanup_chain}"
    );

    let catchswitch_phi = func_region(&ir, "catchswitch_phi");
    assert_pad_first(catchswitch_phi, "cs", "catchswitch");
}
