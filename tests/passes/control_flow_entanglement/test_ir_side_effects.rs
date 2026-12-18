// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_side_effects.rs

//
// 场景：垃圾块克隆允许内存读写与直接调用等副作用指令，同时除/取模操作数被
// 替换为安全的非零常量，全程 verify 通过。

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
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [control_flow_entanglement]
        enabled = true
        other_pct = 0
        uncond_pct = 100
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        twin_pct = 0
        real_block_pct = 0
        pred_level = "fast"

        [[target_func.rules]]
        func = "effects_fn"
        passes = { control_flow_entanglement = {} }

        [[target_func.rules]]
        func = "div_fn"
        passes = { control_flow_entanglement = {} }
    "#;

    let (ir, _logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe_side_effects.ll",
        "cfe,verify",
        toml,
    );

    let scratch_symbol = ir
        .lines()
        .find(|line| line.contains("[4096 x i8]"))
        .and_then(|line| {
            let start = line.find('@')? + 1;
            let end = line[start..].find(|ch: char| ch.is_whitespace() || ch == '=')?;
            Some(line[start..start + end].to_owned())
        })
        .unwrap_or_else(|| panic!("应创建随机命名的 scratch 全局量:\n{ir}"));
    assert!(
        ir.contains("%cfe.pred = call i1 @"),
        "应生成谓词守卫调用:\n{ir}"
    );

    let effects = func_region(&ir, "effects_fn");
    assert!(
        effects.contains("blk_"),
        "effects_fn 应生成垃圾块:\n{effects}"
    );
    let has_side_effect_clone = effects.lines().any(|line| {
        let line = line.trim();
        (line.contains(&format!("@{scratch_symbol}"))
            && (line.contains("load ") || line.contains("store ")))
            || (line.contains("cfe.gbg") && line.contains("call i32 @callee"))
    });
    assert!(
        has_side_effect_clone,
        "垃圾块应克隆副作用指令（scratch 读写或直接调用）:\n{effects}"
    );

    let div = func_region(&ir, "div_fn");
    assert!(div.contains("blk_"), "div_fn 应生成垃圾块:\n{div}");
    assert!(
        div.lines().any(|line| {
            let line = line.trim();
            line.contains("cfe.gbg")
                && (line.contains("sdiv")
                    || line.contains("udiv")
                    || line.contains("srem")
                    || line.contains("urem"))
        }),
        "div_fn 垃圾块应克隆除/取模指令:\n{div}"
    );
    for line in div.lines() {
        let line = line.trim();
        for op in ["sdiv", "udiv", "srem", "urem"] {
            let marker = format!(" = {op} i32 ");
            if let Some((_, rhs)) = line.split_once(&marker)
                && let Some((_, divisor)) = rhs.rsplit_once(", ")
            {
                assert_ne!(
                    divisor.trim_end_matches(',').trim(),
                    "0",
                    "垃圾块除/取模不得使用零除数:\n{line}"
                );
            }
        }
    }
}
