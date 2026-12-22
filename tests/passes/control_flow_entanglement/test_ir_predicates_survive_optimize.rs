// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_predicates_survive_optimize.rs

//
// 场景：守卫边在后续 instcombine/simplifycfg/adce 后不得被折叠删除——
// 谓词桩以 inline(always) 展开 `lib_unknown_opaque::verify`（black_box 与原子 nonce）
// 及 ghost state 的原子 volatile 加载抵御常量折叠。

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
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        twin_pct = 0
        real_block_pct = 0
        pred_level = "mixed"
    "#;

    let (ir, _logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe.ll",
        "cfe,instcombine,simplifycfg,adce,verify",
        toml,
    );

    let pred_calls = ir
        .lines()
        .filter(|line| line.contains("call i1 @") && line.contains("cfe.pred"))
        .count();
    assert!(
        pred_calls >= 1,
        "优化后谓词调用应存活 (实际 {pred_calls} 处):\n{ir}"
    );
    assert!(ir.contains("blk_"), "优化后假块应存活:\n{ir}");
    assert!(
        ir.contains("load atomic volatile i32"),
        "噪声 volatile 加载应存活:\n{ir}"
    );
}
