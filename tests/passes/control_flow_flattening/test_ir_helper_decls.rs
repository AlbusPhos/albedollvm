// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_helper_decls.rs

//
// 场景：模块中已存在三个 CFF helper 声明（无函数体）时，应重新链接 helper 定义
// 并完成平坦化，不得误判为已存在而只插入未定义调用。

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
        allocator = "talc"

        [control_flow_flattening]
        enabled = true
        other_pct = 100
        dispatch = "splitmix64"
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_flattening",
        "cff_helper_decls.ll",
        "cff,verify",
        toml,
    );
    assert!(logs.contains("平坦化 f"), "logs:\n{logs}");
    assert!(
        !ir.contains("declare void @_llvm_cff_splitmix64_init")
            && !ir.contains("declare i32 @_llvm_cff_splitmix64_peek")
            && !ir.contains("declare i32 @_llvm_cff_splitmix64_consume"),
        "helper 声明应被链接得到的定义替换:\n{ir}"
    );
    assert!(
        ir.contains("define internal void @_llvm_cff_splitmix64_init"),
        "应包含链接后的 init 定义:\n{ir}"
    );
    let f = func_region(&ir, "f");
    assert!(f.contains("cff.loopEntry"), "f 应被平坦化:\n{f}");
}
