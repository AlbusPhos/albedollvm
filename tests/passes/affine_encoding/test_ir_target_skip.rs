// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_target_skip.rs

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
        other_pct = 0
        encode_pct = 100
        rekey_pct = 100

        [[target_func.rules]]
        func = "target_fn"
        passes = { affine_encoding = {} }

        [[target_func.rules]]
        func = "excluded_fn"
        passes = { affine_encoding = {} }
        exclude = true

        [[target_func.rules]]
        func = "tuned_fn"
        passes = { affine_encoding = { encode_pct = 0 } }
    "#;

    let (ir, logs) = common::run_opt("affine_encoding", "target.ll", "ae,verify", toml);
    assert!(logs.contains("AffineEncoding"), "logs:\n{logs}");

    let target = func_region(&ir, "target_fn");
    assert!(target.contains("ae."), "显式包含函数应被编码:\n{target}");

    let excluded = func_region(&ir, "excluded_fn");
    assert!(!excluded.contains("ae."), "排除函数不应被编码:\n{excluded}");

    let tuned = func_region(&ir, "tuned_fn");
    assert!(
        !tuned.contains("ae."),
        "规则覆盖 encode_pct=0 应跳过编码:\n{tuned}"
    );

    let abstain = func_region(&ir, "abstain_fn");
    assert!(
        !abstain.contains("ae."),
        "未命中规则且 other_pct=0 时应跳过:\n{abstain}"
    );
}
