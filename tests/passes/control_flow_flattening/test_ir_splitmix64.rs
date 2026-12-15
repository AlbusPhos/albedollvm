// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_splitmix64.rs

//
// 场景：权重强制 SplitMix64，确认对应 helper 族被链接、调用并生成诱饵 case。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [control_flow_flattening]
        enabled = true
        other_pct = 0
        splitmix64_weight = 100
        xoshiro_weight = 0
        cwg_weight = 0

        [[target_func.rules]]
        func = "loopy"
        passes = { control_flow_flattening = { decoy_cases = 2 } }
        exclude = false
    "#;

    let (ir, logs) = common::run_opt("control_flow_flattening", "cff.ll", "cff,verify", toml);
    assert!(logs.contains("SplitMix64"), "logs:\n{logs}");
    assert!(logs.contains("完成"), "应输出汇总日志:\n{logs}");
    assert!(
        ir.contains("_llvm_cff_splitmix64_peek"),
        "应链接 SplitMix64 helper:\n{ir}"
    );
    assert!(
        !ir.contains("_llvm_cff_xoshiro_peek"),
        "不应链接未使用的 helper:\n{ir}"
    );
    assert!(ir.contains("cff.loopEntry"), "loopy 应被平坦化:\n{ir}");
    assert!(ir.contains("cff.decoyTrap"), "应生成诱饵块:\n{ir}");
    assert!(
        !ir.contains("cff.sw.next"),
        "未选中的函数不应被平坦化:\n{ir}"
    );
}
