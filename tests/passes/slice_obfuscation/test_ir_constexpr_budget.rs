// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_constexpr_budget.rs

//
// 场景：一条 add ConstantExpr 的左侧短链与右侧更长的 ptrtoint/inttoptr/gep 链都引用 @g。
// 旧的共享 32 节点预算会在看到右侧 @g 之前耗尽，并把耗尽当成“不引用”后仍装上父指令。
// 修复后要么两侧都物化且不再引用原 @g 的那条 constexpr，要么整条 add 保持原样。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i64 @{name}(");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

/// 父 add/sub 不得一侧已是运行期值、另一侧仍引用原 @g。
fn has_mixed_parent(ir: &str) -> bool {
    ir.lines().any(|line| {
        let trimmed = line.trim();
        let is_add_sub = trimmed.contains("= add ") || trimmed.contains("= sub ");
        is_add_sub && trimmed.contains("@g") && trimmed.contains('%')
    })
}

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [slice_obfuscation]
        enabled = true
        other_pct = 0
        other_level = 1

        [[slice_obfuscation.rules]]
        name = "ConstExprBudget"
        min_len = 24
        max_len = 32
        substr = ["sk-live-"]
        level = 0
    "#;

    let (ir, logs) = common::run_opt(
        "slice_obfuscation",
        "constexpr_budget.ll",
        "so,verify",
        toml,
    );

    assert!(
        logs.contains("发现 1 个待混淆常量数组"),
        "应命中常量数组规则，日志：\n{logs}"
    );
    assert!(
        !has_mixed_parent(&ir),
        "预算耗尽不得留下半边物化的 add/sub:\n{ir}"
    );

    let func = func_region(&ir, "use_budget");
    let fully = !func.contains("@g") && func.contains("= add ");
    let intact = func.contains("ret i64 add (")
        && func.matches("@g").count() >= 2
        && !func.contains("= add ");
    let failed = logs.contains("ConstantExpr 引用失败");
    if failed {
        assert!(
            intact,
            "物化失败时应保持原 add constexpr，而不是半截替换:\n{func}\n{logs}"
        );
    } else {
        assert!(
            fully,
            "物化成功后不得再引用原 @g 的 constexpr:\n{func}\n{logs}"
        );
        assert!(
            !ir.contains("sk-live-0123456789abcdef"),
            "两侧物化后明文常量不得保留：\n{ir}"
        );
    }
}
