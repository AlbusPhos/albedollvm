// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_twin_ptr_scratch.rs

//
// 场景：仅命中 twin 站点且 twin_pool 含 ptrtoint/bitcast 指针运算时，
// 仍应创建 w* scratch 全局量供克隆纯运算合成指针操作数；反向验证普通调用
// 的被调函数指针操作数不会误触发创建 scratch 全局量，全程 verify 通过。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, signature: &str) -> &'a str {
    let marker = format!("define {signature}");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {signature}:\n{ir}"));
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
        other_pct = 100
        uncond_pct = 0
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        twin_pct = 100
        real_block_pct = 0

        [[target_func.rules]]
        func = "call_only"
        passes = { control_flow_entanglement = {
            uncond_pct = 100,
            twin_pct = 0,
        } }
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "twin_ptr_scratch.ll",
        "cfe,verify",
        toml,
    );
    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");

    let scratch_lines: Vec<&str> = ir
        .lines()
        .filter(|line| line.contains("[4096 x i8]"))
        .collect();
    assert_eq!(
        scratch_lines.len(),
        1,
        "仅 twin 指针运算应创建一个 scratch 全局量，call callee 不应误触发:\n{ir}"
    );
    let scratch_line = scratch_lines[0];
    let scratch_symbol = scratch_line
        .split_once('@')
        .and_then(|(_, rest)| {
            rest.split(|ch: char| ch.is_whitespace() || ch == '=')
                .next()
        })
        .filter(|symbol| !symbol.is_empty())
        .unwrap_or_else(|| panic!("无法解析 scratch 全局量名:\n{ir}"));
    assert!(
        scratch_symbol.starts_with('w'),
        "scratch 全局量应使用 w* 随机名，实际为 {scratch_symbol}:\n{ir}"
    );

    let twin_region = func_region(&ir, "i64 @twin_ptr_ops(");
    assert!(
        twin_region.contains("cfe.twop"),
        "twin 块应克隆纯计算指令:\n{twin_region}"
    );
    assert!(
        twin_region.contains(&format!("@{scratch_symbol}")),
        "twin 块克隆指针运算应引用 scratch 全局量 @{scratch_symbol}:\n{twin_region}"
    );

    let call_region = func_region(&ir, "i32 @call_only(");
    assert!(
        !call_region.contains(&format!("@{scratch_symbol}")),
        "纯调用克隆函数不应引用为其他函数创建的 scratch 全局量:\n{call_region}"
    );
}
