// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_cross_target_mismatch.rs

//
// 场景：模块目标架构与 rs2ir 编译目标架构不一致时，宏模板会被 cfg 裁为空函数，
// 必须明确报错并跳过注入，而不是静默记录已注入空模板。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "aarch64-unknown-linux-gnu"

        [anti_disassembly]
        enabled = true
        other_pct = 100
        insert_count_max = 0
        insert_pct = 0
        asm_count = 1
        asm_garbage = 8
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "anti.ll", "ad,verify", toml);

    assert!(
        logs.contains("不一致，跳过 anti-disassembly 注入"),
        "应输出目标架构不一致错误:\n{logs}"
    );
    assert!(
        !ir.contains("asm sideeffect") && !ir.contains("__ollvm_anti_"),
        "目标不一致时不得修改 IR:\n{ir}"
    );
    assert!(ir.contains("define i32 @target_fn(i32 %x)"));
}
