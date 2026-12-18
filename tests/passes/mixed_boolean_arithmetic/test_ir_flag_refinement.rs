// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_flag_refinement.rs
//
// 场景：默认 poison_refinement_enabled = true 时，带 nsw/nuw/disjoint 的指令
// 被无 flag 包裹算术 MBA 精化替换；icmp samesign 仍保持原样。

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
    // 不显式设置 poison_refinement_enabled，验证默认启用。
    let toml = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 100
        inst_pct = 100
        min_bitwidth = 8
    "#;

    let (ir, _logs) = common::run_opt("mixed_boolean_arithmetic", "flags.ll", "mba,verify", toml);
    let flags_fn = func_region(&ir, "flags_fn");

    // samesign 不在本开关范围内，必须继续跳过。
    for expected in ["icmp samesign eq i32 %e, %x", "icmp samesign ne i32 %e, %y"] {
        assert!(
            flags_fn.contains(expected),
            "icmp samesign 应保持原样 ({expected}):\n{flags_fn}"
        );
    }

    // nsw/nuw/disjoint 指令应被替换为无 flag 的包裹算术表达式。
    for unexpected in [
        "add nsw i32",
        "add nuw i32",
        "sub nsw i32",
        "sub nuw i32",
        "or disjoint i32",
    ] {
        assert!(
            !flags_fn.contains(unexpected),
            "默认 poison refinement 应移除标志 ({unexpected}):\n{flags_fn}"
        );
    }
    for prefix in [
        "mba.add.",
        "mba.sub.",
        "mba.or.",
        "mba.xor.",
        "mba.icmp.xor",
    ] {
        assert!(
            flags_fn.contains(prefix),
            "flags_fn 应包含 {prefix} MBA 中间指令:\n{flags_fn}"
        );
    }
}
