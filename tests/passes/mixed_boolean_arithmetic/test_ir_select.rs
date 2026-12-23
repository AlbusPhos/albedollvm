// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_select.rs
//
// 场景：`select` 候选按 `b ^ ((a ^ b) & sext(c))` 展开，覆盖标量、定长向量与
// 可扩展向量；浮点与指针 select 不参与。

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
        [mixed_boolean_arithmetic]
        enabled = true
        other_pct = 100
        inst_pct = 100
    "#;

    let (ir, logs) = common::run_opt("mixed_boolean_arithmetic", "select.ll", "mba,verify", toml);
    assert!(logs.contains("完成 MBA 指令替换"), "logs:\n{logs}");

    for name in ["scalar_select", "vector_select", "scalable_select"] {
        let region = func_region(&ir, name);
        assert!(
            region.contains("mba.select.mask")
                && region.contains("mba.select.xor")
                && region.contains("mba.select.and"),
            "{name} 应被 select MBA 替换:\n{region}"
        );
        assert!(
            !region.contains(" select "),
            "{name} 原 select 应被删除:\n{region}"
        );
    }

    for name in ["float_select", "ptr_select"] {
        let region = func_region(&ir, name);
        assert!(
            !region.contains("mba."),
            "{name} 非整数 select 不应被替换:\n{region}"
        );
    }
}
