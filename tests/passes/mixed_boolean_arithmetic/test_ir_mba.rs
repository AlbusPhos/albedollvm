// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_mba.rs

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

fn func_region_i64<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i64 @{name}(");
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
    "#;

    let (ir, logs) = common::run_opt(
        "mixed_boolean_arithmetic",
        "substitute.ll",
        "mba,verify",
        toml,
    );
    assert!(logs.contains("MixedBooleanArithmetic"), "logs:\n{logs}");
    assert!(logs.contains("完成 MBA 指令替换"), "logs:\n{logs}");
    assert!(logs.contains("MBA 指令替换完成"), "logs:\n{logs}");

    // 纯 MBA 不应新增全局量。
    assert!(
        !ir.lines().any(|line| line.trim_start().starts_with('@')),
        "纯 MBA 不应新增全局量:\n{ir}"
    );

    let arith = func_region(&ir, "arith");
    for prefix in [
        "mba.add.",
        "mba.sub.",
        "mba.xor.",
        "mba.and.",
        "mba.or.",
        "mba.icmp.xor",
    ] {
        assert!(
            arith.contains(prefix),
            "arith 应包含 {prefix} MBA 中间指令:\n{arith}"
        );
    }

    let const_user = func_region_i64(&ir, "const_user");
    assert!(
        const_user.contains("mba.add.") && const_user.contains("mba.xor."),
        "常量操作数应正常参与 MBA 替换:\n{const_user}"
    );
    assert!(
        !const_user.contains("load "),
        "常量操作数不应触发额外内存加载:\n{const_user}"
    );

    let gated = func_region(&ir, "gated_ops");
    assert!(gated.contains("mba.add."), "i4 加法应被替换:\n{gated}");
    assert!(
        gated.contains("icmp ult i32"),
        "非 eq/ne 比较不应被替换:\n{gated}"
    );

    let naked = func_region(&ir, "naked_fn");
    assert!(!naked.contains("mba."), "naked 函数不应被替换:\n{naked}");
    assert!(
        ir.contains("declare i32 @sink(i32)"),
        "声明函数不应被改写:\n{ir}"
    );
}
