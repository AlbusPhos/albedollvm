// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/mixed_boolean_arithmetic/test_ir_target_skip.rs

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
        other_pct = 0
        inst_pct = 100

        [[target_func.rules]]
        func = "target_fn"
        passes = { mixed_boolean_arithmetic = {} }

        [[target_func.rules]]
        func = "excluded_fn"
        passes = { mixed_boolean_arithmetic = {} }
        exclude = true

        [[target_func.rules]]
        func = "tuned_fn"
        passes = { mixed_boolean_arithmetic = { inst_pct = 0 } }
    "#;

    let (ir, logs) = common::run_opt("mixed_boolean_arithmetic", "target.ll", "mba,verify", toml);
    assert!(logs.contains("MixedBooleanArithmetic"), "logs:\n{logs}");

    let target = func_region(&ir, "target_fn");
    assert!(
        target.contains("mba.add."),
        "显式包含函数应执行 MBA 替换:\n{target}"
    );
    assert!(
        !ir.contains("__is_noise_pool"),
        "纯 MBA 不应创建噪音池:\n{ir}"
    );

    let excluded = func_region(&ir, "excluded_fn");
    assert!(
        !excluded.contains("mba."),
        "排除函数不应被替换:\n{excluded}"
    );

    let tuned = func_region(&ir, "tuned_fn");
    assert!(
        !tuned.contains("mba."),
        "规则覆盖 inst_pct=0 应关闭替换:\n{tuned}"
    );

    let abstain = func_region(&ir, "abstain_fn");
    assert!(
        !abstain.contains("mba."),
        "未命中规则且 other_pct=0 时应跳过:\n{abstain}"
    );
}
