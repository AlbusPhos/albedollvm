// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_freezes_undef.rs
//
// 场景：undef/poison 操作数在 MBA 展开前各冻结一次，展开图共享冻结后的 SSA 值，
// 不再让 MBA 中间指令重复出现 undef/poison。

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

fn mba_lines_are_frozen(region: &str, function: &str) {
    for line in region
        .lines()
        .filter(|line| line.contains("mba.") && !line.contains("= freeze "))
    {
        assert!(
            !line.contains("undef") && !line.contains("poison"),
            "函数 {function} 的 MBA 中间指令不应直接使用 undef/poison:\n{region}"
        );
    }
}

#[test]
fn run() {
    let toml = r#"
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 100
        inst_pct = 100
        min_bitwidth = 8
    "#;

    let (ir, _logs) = common::run_opt("mixed_boolean_arithmetic", "undef.ll", "mba,verify", toml);

    let scalar = func_region(&ir, "scalar_mix");
    assert_eq!(
        scalar.matches("undef").count(),
        1,
        "标量 undef 应只保留在 freeze 输入中:\n{scalar}"
    );
    assert_eq!(
        scalar.matches("poison").count(),
        1,
        "标量 poison 应只保留在 freeze 输入中:\n{scalar}"
    );
    assert!(
        scalar.contains("freeze i32 undef"),
        "缺少标量 undef freeze:\n{scalar}"
    );
    assert!(
        scalar.contains("freeze i32 poison"),
        "缺少标量 poison freeze:\n{scalar}"
    );
    assert!(
        scalar.contains("mba.add.") && scalar.contains("mba.icmp.xor"),
        "标量候选应完成 MBA 替换:\n{scalar}"
    );
    mba_lines_are_frozen(scalar, "scalar_mix");

    let vector = func_region(&ir, "vector_mix");
    assert_eq!(
        vector.matches("undef").count(),
        1,
        "向量 undef 应只保留在 freeze 输入中:\n{vector}"
    );
    assert_eq!(
        vector.matches("poison").count(),
        1,
        "向量 poison 应只保留在 freeze 输入中:\n{vector}"
    );
    assert!(
        vector.contains("freeze <4 x i32> undef"),
        "缺少固定向量 undef freeze:\n{vector}"
    );
    assert!(
        vector.contains("freeze <4 x i32> poison"),
        "缺少固定向量 poison freeze:\n{vector}"
    );
    assert!(
        vector.contains("mba.add.") && vector.contains("mba.icmp.xor"),
        "向量候选应完成 MBA 替换:\n{vector}"
    );
    mba_lines_are_frozen(vector, "vector_mix");

    let scalable = func_region(&ir, "scalable_mix");
    assert_eq!(
        scalable.matches("poison").count(),
        1,
        "可扩展向量 poison 应只保留在 freeze 输入中:\n{scalable}"
    );
    assert!(
        scalable.contains("freeze <vscale x 4 x i32> poison"),
        "缺少可扩展向量 poison freeze:\n{scalable}"
    );
    assert!(
        scalable.contains("mba.add."),
        "可扩展向量应完成 MBA 替换:\n{scalable}"
    );
    mba_lines_are_frozen(scalable, "scalable_mix");

    let both = func_region(&ir, "both_mix");
    assert_eq!(
        both.matches("undef").count(),
        2,
        "两个 undef 操作数应各自 freeze 一次:\n{both}"
    );
    assert_eq!(
        both.matches("freeze i32 undef").count(),
        2,
        "a、b 两个 undef 操作数应产生两条 freeze:\n{both}"
    );
    assert!(
        both.contains("mba.add."),
        "both_mix 应完成 MBA 替换:\n{both}"
    );
    mba_lines_are_frozen(both, "both_mix");

    let flagged = func_region(&ir, "flagged_mix");
    assert_eq!(
        flagged.matches("undef").count(),
        1,
        "带 nsw 的 undef 也应只 freeze 一次:\n{flagged}"
    );
    assert!(
        flagged.contains("freeze i32 undef"),
        "缺少带标志用例的 freeze:\n{flagged}"
    );
    assert!(
        !flagged.contains("add nsw"),
        "默认 refinement 应移除 nsw 标志:\n{flagged}"
    );
    assert!(
        flagged.contains("mba.add."),
        "带 nsw 的候选应完成 MBA 替换:\n{flagged}"
    );
    mba_lines_are_frozen(flagged, "flagged_mix");
}
