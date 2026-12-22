// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_cargo_e2e.rs

//
// 场景：效果验证——真实 Cargo 工程在重复两轮 `bbs,cfe` 流水线下编译并运行
// （覆盖 bbs 切分后由 cfe 守卫，以及重复执行两 Pass 时的语义保持），
// 直块/循环/match/递归的语义自检全部通过。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [basic_block_split]
        enabled = true
        other_pct = 0

        [control_flow_entanglement]
        enabled = true
        other_pct = 0
        pred_level = "mixed"
        uncond_pct = 100
        cond_br_pct = 100
        switch_pct = 100
        invoke_pct = 100
        twin_pct = 40

        [[target_func.rules]]
        path = ["demo"]
        passes = { basic_block_split = {}, control_flow_entanglement = {} }
    "#;

    let bin_path = common::build_demo(
        "control_flow_entanglement",
        "cfe",
        "bbs,cfe,bbs,cfe",
        Some(toml),
    );
    common::run_demo(&bin_path, &[]);
}
