// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_ir_edge_forms.rs
//
// 场景：边界 IR 形态在切分下保持合法（全程 verify）：
// - switch_phi：switch 分发块被切分，merge 的多前驱 PHI 保持完整；
// - constexpr_fn：操作数含 ConstantExpr（GEP 常量表达式）的块被切分；
// - varargs_fn：变参函数（含 va_arg）被切分；
// - comdat_fn：comdat 函数被切分且组归属保留；
// - musttail_fn：含 musttail 调用的块可切，但 musttail 调用仍紧跟 ret；
// - invoke_long：invoke 之前的指令可切，invoke 留在尾块且 unwind 边不变；
// - callbr_fn：callbr 之前的指令可切，间接目标块不变；
// - eh_pad_long：landingpad 之后的后缀可切，pad 仍是块首；
// - win_eh_pad：cleanuppad 之后的后缀可切，cleanupret 保留；
// - empty_fn：仅终结符的空函数不切分、不崩溃。

#[path = "../../common/mod.rs"]
mod common;

/// 返回标签块的首条非空指令文本（opt 会在标签行尾附 `; preds = ...` 注释）。
fn label_first_inst<'a>(region: &'a str, label: &str) -> &'a str {
    let marker = format!("\n{label}:");
    let start = region
        .find(&marker)
        .unwrap_or_else(|| panic!("region 中找不到标签 {label}:\n{region}"));
    region[start + 1..]
        .lines()
        .skip(1)
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
}

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i32 @{name}(");
    let start = ir
        .find(&marker)
        .or_else(|| ir.find(&format!("define void @{name}(")))
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

#[test]
fn run() {
    let toml = r#"
        [basic_block_split]
        enabled = true
        other_pct = 100
        split_pct = 100
        max_added_blocks = 30
    "#;

    let (ir, _logs) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", toml);

    let switch_phi = func_region(&ir, "switch_phi");
    assert!(
        switch_phi.contains("bbs.split"),
        "switch_phi 入口块应被切分:\n{switch_phi}"
    );
    assert!(
        switch_phi.contains("phi i32"),
        "多前驱 PHI 应保留:\n{switch_phi}"
    );

    let constexpr_fn = func_region(&ir, "constexpr_fn");
    assert!(
        constexpr_fn.contains("bbs.split"),
        "含 ConstantExpr 操作数的块应可切分:\n{constexpr_fn}"
    );

    let varargs_fn = func_region(&ir, "varargs_fn");
    assert!(
        varargs_fn.contains("bbs.split"),
        "变参函数应被切分:\n{varargs_fn}"
    );
    assert!(
        varargs_fn.contains("va_arg"),
        "va_arg 应保留:\n{varargs_fn}"
    );

    let musttail_fn = func_region(&ir, "musttail_fn");
    assert!(
        musttail_fn.contains("bbs.split"),
        "含 musttail 调用的块应可切分:\n{musttail_fn}"
    );
    assert!(
        musttail_fn.contains("musttail call i32 @sink(i32 %a5)\n  ret i32 %r"),
        "musttail 调用必须仍紧跟 ret:\n{musttail_fn}"
    );

    let invoke_long = func_region(&ir, "invoke_long");
    assert!(
        invoke_long.contains("bbs.split"),
        "invoke 之前的指令应被切分:\n{invoke_long}"
    );
    assert!(
        invoke_long.contains("invoke i32 @sink"),
        "invoke 应保留:\n{invoke_long}"
    );
    assert!(
        invoke_long.contains("unwind label %lp"),
        "invoke unwind 目标应保持不变:\n{invoke_long}"
    );
    assert!(
        label_first_inst(invoke_long, "lp").starts_with("%l = landingpad"),
        "landingpad 应保持在块首:\n{invoke_long}"
    );

    let callbr_fn = func_region(&ir, "callbr_fn");
    assert!(
        callbr_fn.contains("bbs.split"),
        "callbr 之前的指令应被切分:\n{callbr_fn}"
    );
    assert!(
        callbr_fn.contains("callbr void asm"),
        "callbr 应保留:\n{callbr_fn}"
    );
    assert!(
        callbr_fn.contains("[label %indirect]"),
        "callbr 间接目标应保留:\n{callbr_fn}"
    );

    let eh_pad_long = func_region(&ir, "eh_pad_long");
    let lp = eh_pad_long
        .find("lp:")
        .unwrap_or_else(|| panic!("eh_pad_long 应保留 lp 块:\n{eh_pad_long}"));
    assert!(
        eh_pad_long[lp..].contains("bbs.split"),
        "landingpad 之后的后缀应被切分:\n{}",
        &eh_pad_long[lp..]
    );
    assert!(
        label_first_inst(eh_pad_long, "lp").starts_with("%l = landingpad"),
        "landingpad 应保持在块首:\n{eh_pad_long}"
    );

    let win_eh_pad = func_region(&ir, "win_eh_pad");
    assert!(
        win_eh_pad.contains("bbs.split"),
        "cleanuppad 之后的后缀应被切分:\n{win_eh_pad}"
    );
    assert!(
        label_first_inst(win_eh_pad, "pad").starts_with("%tok = cleanuppad"),
        "cleanuppad 应保持在块首:\n{win_eh_pad}"
    );
    assert!(
        win_eh_pad.contains("cleanupret from %tok unwind to caller"),
        "cleanupret 应保留:\n{win_eh_pad}"
    );

    let comdat_fn = func_region(&ir, "comdat_fn");
    assert!(
        comdat_fn.contains("bbs.split"),
        "comdat 函数应被切分:\n{comdat_fn}"
    );
    assert!(
        comdat_fn.contains("comdat"),
        "comdat 组归属应保留:\n{comdat_fn}"
    );

    let empty_fn = func_region(&ir, "empty_fn");
    assert!(
        !empty_fn.contains("bbs.split"),
        "仅终结符的空函数不应被切分:\n{empty_fn}"
    );
}
