// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_win_eh_gate.rs

//
// 场景：含 WinEH funclet（cleanuppad 及带 token 的 funclet 调用）的函数不再整函数
// 跳过：funclet 外的普通块照常纠缠，funclet 内新增的谓词调用必须携带
// `"funclet"` operand bundle，pad 保持块首，IR verify 通过。

#[path = "../../common/mod.rs"]
mod common;

/// 返回标签块的首条非空指令文本（opt 会在标签行尾附 `; preds = ...` 注释）。
fn label_first_inst<'a>(ir: &'a str, label: &str) -> &'a str {
    let marker = format!("\n{label}:");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到标签 {label}:\n{ir}"));
    ir[start + 1..]
        .lines()
        .skip(1)
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
}

/// 截取从 `from` 标记到 `to` 标记（不含）之间的 IR 片段。
fn region<'a>(ir: &'a str, from: &str, to: &str) -> &'a str {
    let start = ir
        .find(from)
        .unwrap_or_else(|| panic!("IR 中找不到 {from}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest.find(to).unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [control_flow_entanglement]
        enabled = true
        other_pct = 100
        uncond_pct = 100
        twin_pct = 0
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        real_block_pct = 0
    "#;

    let (ir, logs) = common::run_opt("control_flow_entanglement", "win_eh.ll", "cfe,verify", toml);

    assert!(
        !logs.contains("WinEH funclet/token"),
        "含 funclet 的函数不应再整函数跳过:\n{logs}"
    );
    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");
    assert!(ir.contains("cleanuppad within none"));
    assert!(ir.contains("cleanupret from %tok unwind to caller"));
    assert!(
        label_first_inst(&ir, "pad").starts_with("%tok = cleanuppad"),
        "cleanuppad 应保持在块首:\n{ir}"
    );

    // funclet 外的普通块：守卫调用不带 funclet bundle。
    let normal = region(&ir, "next:", "pad:");
    assert!(normal.contains("cfe.pred"), "普通块应被纠缠:\n{normal}");
    assert!(
        !normal.contains("funclet\""),
        "funclet 外的守卫调用不应携带 funclet bundle:\n{normal}"
    );

    // funclet 内的普通块：守卫调用必须携带指向本 funclet 的 bundle。
    let funclet = &ir[ir.find("pad_more:").expect("应保留 pad_more 块")..];
    assert!(
        funclet.contains("cfe.pred"),
        "funclet 内的普通块应被纠缠:\n{funclet}"
    );
    assert!(
        funclet.contains(r#"[ "funclet"(token %tok) ]"#),
        "funclet 内的守卫调用应携带 funclet bundle:\n{funclet}"
    );
}
