// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_self_loop_fake_target.rs

//
// 场景：自环无条件边不收集为 twin/守卫站点，且已存在的 `__llvm_cfe_blk*`
// 假块不能作为 trampoline / 真实块目标；无可处理站点时保持 IR 不变。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [control_flow_entanglement]
        enabled = true
        other_pct = 100
        uncond_pct = 100
        twin_pct = 100
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        real_block_pct = 0
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe_self_loop_fake_target.ll",
        "cfe,verify",
        toml,
    );

    assert!(
        logs.contains("当前模块没有可纠缠的函数"),
        "自环与既有假块目标均不应产生站点:\n{logs}"
    );
    assert!(!ir.contains("cfe.pred"), "不应链接谓词桩:\n{ir}");
    assert!(ir.contains("br label %loop"), "自环边应保持不变:\n{ir}");
    assert!(
        ir.contains("br label %__llvm_cfe_blk_preexisting_0"),
        "既有假块目标边应保持不变:\n{ir}"
    );
    assert!(!ir.contains("cfe.tw"), "自环不应生成 twin 块:\n{ir}");
}
