// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_memory_attrs.rs

//
// 场景：CFE 注入 ghost_state 的原子访问与谓词调用后，必须移除原函数的
// readnone / memory(none) 等内存/副作用属性，并将幽灵状态访问标记为 atomic monotonic。

#[path = "../../common/mod.rs"]
mod common;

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
        "memory_attrs.ll",
        "cfe,verify",
        toml,
    );

    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");
    let target_headers: Vec<&str> = ir
        .lines()
        .filter(|line| line.starts_with("define i32 @fn_"))
        .collect();
    assert_eq!(target_headers.len(), 2, "应保留两个目标函数:\n{ir}");
    for header in target_headers {
        let attrs = header
            .split_once(')')
            .map(|(_, rest)| rest.trim())
            .unwrap_or("");
        assert!(
            attrs == "{" || (!attrs.contains("memory(") && !attrs.contains("readnone")),
            "注入访问后不得保留不兼容的内存属性：{header}"
        );
    }
    assert!(
        ir.contains("define i32 @fn_readnone(i32 %x) {")
            && ir.contains("define i32 @fn_memory_none(i32 %x) {"),
        "被改写函数不应再带有函数级属性组引用:\n{ir}"
    );
    assert!(
        ir.contains("load atomic volatile i32") && ir.contains("store atomic volatile i32"),
        "幽灵状态访问应为 atomic 访问:\n{ir}"
    );
    assert!(
        ir.lines()
            .filter(|line| {
                line.contains("load atomic volatile i32")
                    || line.contains("store atomic volatile i32")
            })
            .all(|line| line.contains("monotonic")),
        "原子访问应使用 monotonic ordering:\n{ir}"
    );
}
