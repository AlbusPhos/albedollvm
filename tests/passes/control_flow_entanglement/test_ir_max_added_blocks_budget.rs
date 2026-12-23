// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_max_added_blocks_budget.rs

//
// 场景：`max_added_blocks` 独立于 `skip_total_blocks` 限制单函数新增块：
// - branch_chain：预算 3 下首个站点最多用满 3 块，后续站点因预留不足被跳过；
// - switch_phi：预算 4 时 switch 目标数按剩余预算封顶为 1，只生成一个 trampoline。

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

/// 从 “新增 N 个块” 统计日志中取出某函数新增块数。
fn added_blocks_of(logs: &str, func: &str) -> usize {
    let marker = format!("函数 {func} 共纠缠");
    let line = logs
        .lines()
        .find(|line| line.contains(&marker))
        .unwrap_or_else(|| panic!("日志中找不到函数 {func} 的统计:\n{logs}"));
    let tail = &line[line.find("新增 ").expect("统计行应含新增块数") + "新增 ".len()..];
    tail[..tail.find(' ').expect("新增块数后应有空格")]
        .parse()
        .expect("新增块数应为整数")
}

#[test]
fn run() {
    let uncond_toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [control_flow_entanglement]
        enabled = true
        other_pct = 100
        max_added_blocks = 3
        uncond_pct = 100
        twin_pct = 0
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        real_block_pct = 0
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe.ll",
        "cfe,verify",
        uncond_toml,
    );
    assert!(
        logs.contains("超过剩余预算"),
        "预算耗尽后应跳过后续站点:\n{logs}"
    );
    assert!(
        added_blocks_of(&logs, "branch_chain") <= 3,
        "branch_chain 新增块数不应超过 max_added_blocks = 3:\n{logs}"
    );
    assert!(ir.contains("branch_chain"), "branch_chain 应保留:\n{ir}");

    let switch_toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [control_flow_entanglement]
        enabled = true
        other_pct = 100
        max_added_blocks = 4
        uncond_pct = 0
        twin_pct = 0
        cond_br_pct = 0
        switch_pct = 100
        invoke_pct = 0
        real_block_pct = 0
    "#;

    let (ir, _logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe.ll",
        "cfe,verify",
        switch_toml,
    );
    let switch_phi = func_region(&ir, "switch_phi");
    assert!(
        switch_phi.contains("_sw0"),
        "switch 应至少改写一个目标:\n{switch_phi}"
    );
    assert!(
        !switch_phi.contains("_sw1"),
        "预算 4 时 switch 只应改写一个目标:\n{switch_phi}"
    );
}
