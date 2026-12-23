// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_poison_refinement.rs

//
// 场景：poison_refinement_enabled = true 时允许丢弃 nsw/nuw 改写带标志指令，
// 并允许 samesign 的 icmp eq/ne（改写时必须清除 samesign 标志）。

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
        [affine_encoding]
        enabled = true
        other_pct = 100
        skip_total_insts = 20000
        max_replaced_insts = 4096
        encode_pct = 100
        rekey_pct = 100
        poison_refinement_enabled = true
    "#;

    let (ir, _logs) = common::run_opt("affine_encoding", "flags.ll", "ae,verify", toml);

    let trunc_nuw = func_region(&ir, "trunc_nuw");
    assert!(
        trunc_nuw.contains("ae."),
        "开启 poison refinement 后带 nuw 的 trunc 应参与编码:\n{trunc_nuw}"
    );
    assert!(
        !trunc_nuw.contains("trunc nuw"),
        "改写时不应保留 nuw:\n{trunc_nuw}"
    );

    let trunc_nsw = func_region(&ir, "trunc_nsw");
    assert!(
        trunc_nsw.contains("ae."),
        "开启 poison refinement 后带 nsw 的 trunc 应参与编码:\n{trunc_nsw}"
    );
    assert!(
        !trunc_nsw.contains("trunc nsw"),
        "改写时不应保留 nsw:\n{trunc_nsw}"
    );

    let samesign_eq = func_region(&ir, "samesign_eq");
    assert!(
        !samesign_eq.contains("icmp samesign"),
        "改写 samesign 比较时必须清除该标志:\n{samesign_eq}"
    );
    assert!(
        samesign_eq.contains("icmp eq i32"),
        "eq 比较应保留:\n{samesign_eq}"
    );

    let samesign_ne = func_region(&ir, "samesign_ne");
    assert!(
        !samesign_ne.contains("icmp samesign"),
        "改写 samesign 比较时必须清除该标志:\n{samesign_ne}"
    );
}
