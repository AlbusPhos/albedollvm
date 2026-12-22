// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_stress.rs

//
// 场景：压测——挂载 `cfe` 编译并运行公共压测样例，全部检查项必须通过。
//
// 保留 other_pct 对依赖 crate / build-std 的抽样以覆盖后续新增边界情况；
// target_func 规则把样例自身语义检查模块降为 fast + 较低边概率，
// 并排除大循环函数、限制超大解释器函数展开，避免 CFE 运行时开销拖垮检查超时。

#![cfg(all(target_os = "linux", target_arch = "x86_64", albedollvm_wsl2))]

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-pc-windows-gnu"
        allocator = "talc"

        [control_flow_entanglement]
        enabled = true
        other_pct = 25

        # 2M 逐字节随机填充热循环不参与 CFE，避免与语义无关的吞吐放大检查耗时。
        [[target_func.rules]]
        path = ["stress_cargo", "web", "fetch_large_payload"]
        passes = { control_flow_entanglement = {} }
        exclude = true

        # 逐模块列举可降级规则：统一使用 fast 谓词与 30% 边概率并限制块数，
        # 控制 CFE 运行时开销；未列举的辅助模块（如 `stress_cargo::check`）
        # 与其余代码留给 other_pct 抽样覆盖。
        [[target_func.rules]]
        path = ["stress_cargo", "cfg_switch"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "concurrency"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "const_slice"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "ffi_abi"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "inline_asm"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "intrinsics_fp"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "regex_dfa"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "simd"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "unknown_vm"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "unknown_vm_checks"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "unwind"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30

        [[target_func.rules]]
        path = ["stress_cargo", "web"]
        exclude = false
        [target_func.rules.passes.control_flow_entanglement]
        skip_total_blocks = 512
        pred_level = "fast"
        uncond_pct = 30
        cond_br_pct = 30
        switch_pct = 30
        invoke_pct = 30
        twin_pct = 20
        real_block_pct = 30
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "cfe-wsl2",
        target: Some(common::WINDOWS_GNU_TARGET),
        passes: "cfe",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
