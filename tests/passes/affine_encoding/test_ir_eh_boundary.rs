// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_eh_boundary.rs

//
// 场景：EH/musttail/operand bundle 由整函数跳过改为按块门控：
// 普通块照常编码，pad/musttail/bundle 块只做边界解码，且不在 landingpad 前、
// musttail 与 ret 之间插入指令，最终 verify 通过。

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
        [affine_encoding]
        enabled = true
        other_pct = 100
        skip_total_insts = 20000
        max_replaced_insts = 4096
        encode_pct = 100
        rekey_pct = 100
    "#;

    let (ir, _logs) = common::run_opt("affine_encoding", "eh_boundary.ll", "ae,verify", toml);

    let eh = func_region(&ir, "eh_invoke");
    assert!(eh.contains("ae."), "EH 函数的普通块应被编码:\n{eh}");
    let (_, lp) = eh
        .split_once("\nlp:")
        .unwrap_or_else(|| panic!("缺少 lp 块:\n{eh}"));
    let before_pad = lp.split("landingpad").next().unwrap_or("");
    assert!(
        !before_pad.contains("ae."),
        "landingpad 之前不得插入指令:\n{lp}"
    );

    let musttail = func_region(&ir, "musttail_fn");
    assert!(
        musttail.contains("musttail call i32 @sink(i32 %b)\n  ret i32 %r"),
        "musttail 与 ret 之间不得插入指令:\n{musttail}"
    );

    let bundle = func_region(&ir, "bundle_call");
    assert!(
        bundle.contains("ae."),
        "bundle 函数的普通块应被编码:\n{bundle}"
    );
    let (_, body) = bundle
        .split_once("\nbody:")
        .unwrap_or_else(|| panic!("缺少 body 块:\n{bundle}"));
    assert!(
        body.contains("unknown_bundle"),
        "bundle 调用应保留:\n{body}"
    );
    assert!(
        !body.contains("ae.mul") && !body.contains("ae.addsub"),
        "含 bundle 的块不应建立新的编码域:\n{body}"
    );
}
