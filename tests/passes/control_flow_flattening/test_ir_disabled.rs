// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_disabled.rs

//
// 场景：配置禁用时跳过且 IR 保持不变，并输出禁用跳过日志。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [control_flow_flattening]
        enabled = false
    "#;

    let (ir, logs) = common::run_opt("control_flow_flattening", "cff.ll", "cff,verify", toml);
    assert!(logs.contains("ControlFlowFlattening"), "logs:\n{logs}");
    assert!(logs.contains("禁用"), "应输出禁用跳过日志:\n{logs}");
    assert!(!ir.contains("cff.loopEntry"), "禁用时不应生成分发器:\n{ir}");
    assert!(!ir.contains("_llvm_cff_"), "禁用时不应链接 helper:\n{ir}");
    assert!(ir.contains("phi i32"), "禁用时原 IR 应保持:\n{ir}");
}
