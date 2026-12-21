// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_landingpad_phi.rs

//
// 场景：landingpad 前可有前导 PHI，块门控必须扫描整个基本块识别 landingpad，
// 不得把含前导 PHI 的 EH pad 块当作中间注入候选。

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
        insert_count_max = 4
        insert_pct = 100
        asm_count = 1
        asm_garbage = 8
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "landingpad_phi.ll", "ad,verify", toml);

    assert!(
        logs.contains("已向 1 个函数注入 2 处 anti-disassembly 模板"),
        "含前导 PHI 的 landingpad 块应被门控跳过（仅入口与 ok 块注入）:\n{logs}"
    );
    let func_start = ir.find("define void @lpad_phi_fn").expect("应保留目标函数");
    let func = &ir[func_start..];
    let lp_start = func.find("lp:").expect("应保留 lp 块");
    let lp = &func[lp_start..];
    let lp_end = lp.find("\n}").unwrap_or(lp.len());
    assert!(
        !lp[..lp_end].contains("asm sideeffect"),
        "landingpad 块不得被注入汇编:\n{lp}"
    );
    assert!(
        func.matches("asm sideeffect").count() == 2,
        "入口块与 ok 块各应有 1 处注入（lp 块除外）:\n{func}"
    );
}
