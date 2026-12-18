// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_flags.rs
//
// 场景：trunc nuw/nsw 与 icmp samesign 不得在编码操作数上保留标志；
// 无标志的 add 继续正常编码。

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
        min_bitwidth = 8
        encode_pct = 100
        rekey_pct = 100
    "#;

    let (ir, _logs) = common::run_opt("affine_encoding", "flags.ll", "ae,verify", toml);

    let trunc_nuw = func_region(&ir, "trunc_nuw");
    assert!(
        trunc_nuw.contains("%t = trunc nuw i64 %x to i32"),
        "带 nuw 的 trunc 应保持原样:\n{trunc_nuw}"
    );
    assert!(
        !trunc_nuw.contains("ae."),
        "带 nuw 的 trunc 不应触发编码:\n{trunc_nuw}"
    );

    let trunc_nsw = func_region(&ir, "trunc_nsw");
    assert!(
        trunc_nsw.contains("%t = trunc nsw i64 %x to i32"),
        "带 nsw 的 trunc 应保持原样:\n{trunc_nsw}"
    );
    assert!(
        !trunc_nsw.contains("ae."),
        "带 nsw 的 trunc 不应触发编码:\n{trunc_nsw}"
    );

    let samesign_eq = func_region(&ir, "samesign_eq");
    assert!(
        samesign_eq.contains("icmp samesign eq i32"),
        "samesign eq 应保持原样:\n{samesign_eq}"
    );
    assert!(
        samesign_eq.contains("ae.addsub") && samesign_eq.contains("ae.dec."),
        "add 可编码，但 samesign 比较操作数应边界解码回明文:\n{samesign_eq}"
    );

    let samesign_ne = func_region(&ir, "samesign_ne");
    assert!(
        samesign_ne.contains("icmp samesign ne i32"),
        "samesign ne 应保持原样:\n{samesign_ne}"
    );
    assert!(
        samesign_ne.contains("ae.addsub") && samesign_ne.contains("ae.dec."),
        "add 可编码，但 samesign 比较操作数应边界解码回明文:\n{samesign_ne}"
    );

    let normal_add = func_region(&ir, "normal_add");
    assert!(
        normal_add.contains("ae.addsub"),
        "无标志 add 应继续进入编码域:\n{normal_add}"
    );
}
