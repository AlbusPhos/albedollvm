// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/instruction_substitute/test_ir_target_skip.rs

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
        [instruction_substitute]
        enabled = true
        other_pct = 0
        inst_pct = 100
        const_pct = 100

        [[target_func.rules]]
        func = "target_fn"
        passes = { instruction_substitute = {} }

        [[target_func.rules]]
        func = "excluded_fn"
        passes = { instruction_substitute = {} }
        exclude = true

        [[target_func.rules]]
        func = "tuned_fn"
        passes = { instruction_substitute = { inst_pct = 100, const_pct = 0 } }
    "#;

    let (ir, logs) = common::run_opt("instruction_substitute", "target.ll", "is,verify", toml);
    assert!(logs.contains("InstructionSubst"), "logs:\n{logs}");

    let target = func_region(&ir, "target_fn");
    assert!(
        target.contains("is.add.") && target.contains("is.c."),
        "显式包含函数应同时替换指令与常量:\n{target}"
    );

    let excluded = func_region(&ir, "excluded_fn");
    assert!(!excluded.contains("is."), "排除函数不应被替换:\n{excluded}");

    let tuned = func_region(&ir, "tuned_fn");
    assert!(
        tuned.contains("is.add."),
        "规则覆盖 inst_pct=100 应生效:\n{tuned}"
    );
    assert!(
        !tuned.contains("is.c.") && !tuned.contains("is.noise"),
        "规则覆盖 const_pct=0 应关闭常量分裂:\n{tuned}"
    );
    assert!(
        ir.contains("@__is_noise_pool = internal global i64"),
        "常量分裂应创建共享噪音池:\n{ir}"
    );

    let abstain = func_region(&ir, "abstain_fn");
    assert!(
        !abstain.contains("is."),
        "未命中规则且 other_pct=0 时应跳过:\n{abstain}"
    );
}
