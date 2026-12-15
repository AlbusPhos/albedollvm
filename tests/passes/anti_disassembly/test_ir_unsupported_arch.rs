// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_unsupported_arch.rs

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [anti_disassembly]
        enabled = true
        other_pct = 100
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "anti_aarch64.ll", "ad,verify", toml);
    assert!(
        logs.contains("不支持 anti-disassembly 注入"),
        "logs:\n{logs}"
    );
    assert!(!ir.contains("asm sideeffect"), "非 x86 架构不应注入:\n{ir}");
    assert!(ir.contains("@target_fn"));
}
