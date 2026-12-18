// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_flag_refinement_disabled.rs
//
// 场景：poison_refinement_enabled = false 时恢复旧过滤，nsw/nuw/disjoint 指令保持原样；
// 无标志指令与 icmp samesign 的既有行为不变。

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
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 100
        inst_pct = 100
        min_bitwidth = 8
        poison_refinement_enabled = false
    "#;

    let (ir, _logs) = common::run_opt("mixed_boolean_arithmetic", "flags.ll", "mba,verify", toml);
    let flags_fn = func_region(&ir, "flags_fn");

    for expected in [
        "add nsw i32 %x, %y",
        "add nuw i32 %x, %y",
        "sub nsw i32 %a, %b",
        "sub nuw i32 %c, %x",
        "or disjoint i32 %d, %y",
        "icmp samesign eq i32 %e, %x",
        "icmp samesign ne i32 %e, %y",
    ] {
        assert!(
            flags_fn.contains(expected),
            "关闭 poison refinement 后带标志指令应保持原样 ({expected}):\n{flags_fn}"
        );
    }

    assert!(
        flags_fn.contains("mba.add."),
        "无标志 add 仍应被 MBA 替换:\n{flags_fn}"
    );
    assert!(
        flags_fn.contains("mba.xor."),
        "无标志 xor 仍应被 MBA 替换:\n{flags_fn}"
    );
    assert!(
        flags_fn.contains("mba.icmp.xor"),
        "无标志 icmp ne 仍应被 MBA 替换:\n{flags_fn}"
    );
    assert!(
        !flags_fn.contains("mba.sub."),
        "仅存在带 nsw/nuw 的 sub 时不应产生 MBA sub 中间指令:\n{flags_fn}"
    );
    assert!(
        !flags_fn.contains("mba.or."),
        "仅存在带 disjoint 的 or 时不应产生 MBA or 中间指令:\n{flags_fn}"
    );
}
