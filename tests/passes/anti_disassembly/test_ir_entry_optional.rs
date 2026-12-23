// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_entry_optional.rs
//
// 场景：entry_required = false 时，入口块不满足条件不再跳过整函数，
// 而是记录“无入口保护”并继续注入安全的中间块。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-unknown-linux-gnu"

        [anti_disassembly]
        enabled = true
        other_pct = 100
        insert_count_max = 2
        insert_pct = 100
        asm_count = 1
        asm_garbage = 8
        entry_required = false
    "#;

    let (_ir, logs) = common::run_opt(
        "anti_disassembly",
        "entry_indirectbr.ll",
        "ad,verify",
        toml,
    );

    assert!(
        logs.contains("entry_required = false"),
        "应记录无入口保护：\n{logs}"
    );
    assert!(
        !logs.contains("已跳过整函数"),
        "entry_required = false 时不应跳过整函数：\n{logs}"
    );
    assert!(
        logs.contains("已向 1 个函数注入 2 处 anti-disassembly 模板"),
        "两个安全中间块都应注入：\n{logs}"
    );
}
