// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_win_eh_catchret.rs

//
// 场景：外层 cleanuppad 内的 catchret 延续块必须继承该 cleanuppad，而不是变成无色。
// 根块仍无色，两者都为 None 时仍算同一区域；漏着色的 cont 必须带外层 pad 的 funclet bundle。

#[path = "../../common/mod.rs"]
mod common;

fn is_label_line(line: &str) -> bool {
    let head = line.trim().split(';').next().unwrap_or("").trim();
    head.ends_with(':') && !head.contains(' ') && !head.contains('=')
}

fn block_body<'a>(ir: &'a str, label: &str) -> &'a str {
    let marker = format!("\n{label}:");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到标签 {label}:\n{ir}"));
    let rest = &ir[start + 1..];
    let mut end = rest.len();
    let mut offset = 0usize;
    for (idx, line) in rest.lines().enumerate() {
        if idx == 0 {
            offset += line.len() + 1;
            continue;
        }
        if is_label_line(line) {
            end = offset;
            break;
        }
        offset += line.len() + 1;
    }
    &rest[..end.min(rest.len())]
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

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "win_eh_catchret.ll",
        "cfe,verify",
        toml,
    );

    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");
    assert!(ir.contains("cleanuppad within none"));
    assert!(ir.contains("catchret from %cp to label %cont"));

    let cont = block_body(&ir, "cont");
    assert!(
        cont.lines().any(|line| {
            line.contains("cfe.pred") && line.contains(r#"[ "funclet"(token %outer) ]"#)
        }),
        "cont 上新插入的谓词调用必须携带外层 pad 的 funclet bundle:\n{cont}\n{ir}"
    );

    let normal = block_body(&ir, "normal");
    assert!(normal.contains("cfe.pred"), "无色根块应被纠缠:\n{normal}");
    assert!(
        !normal.contains("funclet"),
        "两个无色根块仍属同一区域，根块谓词不得带 funclet bundle:\n{normal}"
    );
}
