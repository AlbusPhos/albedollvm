// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_simd.rs
//
// 场景：默认启用 SIMD 时，固定宽度与可扩展整数向量的二元运算及 eq/ne 比较均被 MBA 替换。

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
    // 不显式设置 simd_enabled，验证 `simd_enabled` 默认启用。
    let toml = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 100
        inst_pct = 100
        min_bitwidth = 8
    "#;

    let (ir, _logs) = common::run_opt("mixed_boolean_arithmetic", "simd.ll", "mba,verify", toml);

    let simd_ops = func_region(&ir, "simd_ops");
    for prefix in [
        "mba.add.",
        "mba.sub.",
        "mba.xor.",
        "mba.and.",
        "mba.or.",
        "mba.icmp.xor",
    ] {
        assert!(
            simd_ops.contains(prefix),
            "simd_ops 应包含 {prefix} MBA 中间指令:\n{simd_ops}"
        );
    }
    assert!(
        simd_ops.contains("%mask = icmp eq <4 x i32>"),
        "向量 icmp eq 应保持向量比较形态:\n{simd_ops}"
    );
    assert!(
        simd_ops.contains("%mask2 = icmp ne <4 x i32>"),
        "向量 icmp ne 应保持向量比较形态:\n{simd_ops}"
    );

    let simd_const = func_region(&ir, "simd_const");
    assert!(
        simd_const.contains("mba.add.") && simd_const.contains("mba.xor."),
        "向量常量操作数应正常参与 MBA 替换:\n{simd_const}"
    );

    let scalable_ops = func_region(&ir, "scalable_ops");
    assert!(
        scalable_ops.contains("mba.add.")
            && scalable_ops.contains("mba.xor.")
            && scalable_ops.contains("mba.icmp.xor"),
        "可扩展向量应被 MBA 替换:\n{scalable_ops}"
    );
    assert!(
        scalable_ops.contains("icmp ne <vscale x 4 x i32>"),
        "可扩展向量 icmp 应保持向量比较形态:\n{scalable_ops}"
    );

    let scalar_mixed = func_region(&ir, "scalar_mixed");
    assert!(
        scalar_mixed.contains("mba.add."),
        "标量函数仍应被替换:\n{scalar_mixed}"
    );
}
