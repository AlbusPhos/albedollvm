// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_disabled.rs

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [anti_disassembly]
        enabled = false
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "anti.ll", "ad,verify", toml);
    assert!(logs.contains("AntiDisassembly"), "logs:\n{logs}");
    assert!(
        logs.contains("Pass 已在配置中禁用，跳过。"),
        "logs:\n{logs}"
    );
    assert!(!ir.contains("asm sideeffect"), "禁用时不应注入汇编:\n{ir}");
    assert!(!ir.contains("__ollvm_anti_"), "禁用时不应链接模板:\n{ir}");
    assert!(ir.contains("@target_fn"), "原函数应保留:\n{ir}");
}
