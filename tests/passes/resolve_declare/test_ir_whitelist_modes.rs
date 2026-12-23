// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_ir_whitelist_modes.rs

//
// 场景：白名单逃生口与 dso_local 开关。
// - `strict`（默认）：白名单外符号保持原导入；
// - `off`：白名单外符号也解析，但 dso_local 仍被拦截；
// - `extra`：只有显式列出 resolve_declare 的 target_func 规则才放行；
// - `resolve_dso_local = true`：dso_local 声明参与解析。
//
// IR 样本与 rs2ir 目标固定为 x86_64-unknown-linux-gnu，仅在 Linux 上运行。

#![cfg(all(target_os = "linux", not(albedollvm_wsl2)))]

#[path = "../../common/mod.rs"]
mod common;

const BASE_TOML: &str = r#"
    [rust_toolchain]
    toolchain = "__TEST_TOOLCHAIN__"
    target = "x86_64-unknown-linux-gnu"

    [resolve_declare]
    enabled = true
    other_level = 1
    other_pct = 100
"#;

#[test]
fn run() {
    // 1. strict（默认）：白名单外符号被闸门拦截，dso_local 被拦截。
    let toml = format!("{BASE_TOML}    whitelist = \"strict\"\n");
    let (ir, logs) = common::run_opt("resolve_declare", "whitelist_modes.ll", "rd,verify", &toml);
    assert!(
        logs.contains("符号 pure_lookup 未列入系统 C ABI 白名单"),
        "strict 应拦截白名单外符号:\n{logs}"
    );
    assert!(
        logs.contains("跳过 dso_local 外部声明 calloc"),
        "strict 应拦截 dso_local:\n{logs}"
    );
    assert!(!ir.contains("define internal ptr @pure_lookup("), "{ir}");
    assert!(!ir.contains("define internal ptr @calloc("), "{ir}");
    assert!(ir.contains("define internal ptr @malloc("), "{ir}");

    // 2. off：白名单关闭，但 dso_local 仍被拦截。
    let toml = format!("{BASE_TOML}    whitelist = \"off\"\n");
    let (ir, logs) = common::run_opt("resolve_declare", "whitelist_modes.ll", "rd,verify", &toml);
    assert!(
        ir.contains("define internal ptr @pure_lookup("),
        "off 应解析白名单外符号:\n{ir}"
    );
    assert!(
        logs.contains("跳过 dso_local 外部声明 calloc"),
        "off 仍应拦截 dso_local:\n{logs}"
    );
    assert!(!ir.contains("define internal ptr @calloc("), "{ir}");

    // 3. extra + 显式规则：允许绕过白名单；同时打开 dso_local 解析。
    let toml = format!(
        r#"{BASE_TOML}    whitelist = "extra"
    resolve_dso_local = true

    [[target_func.rules]]
    func = "pure_lookup"
    passes = {{ resolve_declare = {{ level = 2 }} }}
"#
    );
    let (ir, _) = common::run_opt("resolve_declare", "whitelist_modes.ll", "rd,verify", &toml);
    assert!(
        ir.contains("define internal ptr @pure_lookup("),
        "extra + 显式规则应放行:\n{ir}"
    );
    assert!(
        ir.contains("define internal ptr @calloc("),
        "resolve_dso_local 应解析 calloc:\n{ir}"
    );

    // 4. extra 但规则未显式列出 resolve_declare：保持拦截。
    let toml = format!(
        r#"{BASE_TOML}    whitelist = "extra"

    [[target_func.rules]]
    func = "pure_lookup"
"#
    );
    let (ir, _) = common::run_opt("resolve_declare", "whitelist_modes.ll", "rd,verify", &toml);
    assert!(
        !ir.contains("define internal ptr @pure_lookup("),
        "extra 无显式放行时不应解析:\n{ir}"
    );
}
