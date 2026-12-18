// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_real_block_pct.rs

//
// 场景：real_block_pct = 100 时，假分支目标优先选用满足 SSA 约束的原始真实基本块，
// 不生成垃圾块且 IR verify 通过；规则级覆盖生效。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i32 @{name}(");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [control_flow_entanglement]
        enabled = true
        other_pct = 0
        uncond_pct = 100
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        twin_pct = 0
        real_block_pct = 0

        [[target_func.rules]]
        func = "switch_phi"
        passes = { control_flow_entanglement = {
            real_block_pct = 100,
        } }
    "#;

    let (ir, logs) = common::run_opt("control_flow_entanglement", "cfe.ll", "cfe,verify", toml);
    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");

    let region = func_region(&ir, "switch_phi");
    assert!(
        !region.contains("blk_"),
        "real_block_pct = 100 命中真实块时不应生成克隆假块:\n{region}"
    );

    let mut guard_count = 0usize;
    for line in region.lines() {
        let line = line.trim();
        if !line.starts_with("br i1 %cfe.pred.cmp") {
            continue;
        }
        let targets: Vec<&str> = line
            .split("label %")
            .skip(1)
            .map(|target| target.trim().trim_end_matches(',').trim())
            .collect();
        assert_eq!(targets.len(), 2, "守卫分支应有两个目标:\n{line}");
        assert!(
            targets.contains(&"merge"),
            "守卫真实边应指向 merge:\n{line}"
        );
        let fake_target = targets
            .iter()
            .copied()
            .find(|target| *target != "merge")
            .expect("缺少假边目标");
        assert!(
            matches!(fake_target, "case0" | "case1" | "case2" | "def"),
            "假边应指向候选真实基本块，实际为 {fake_target}:\n{line}"
        );
        guard_count += 1;
    }
    assert_eq!(
        guard_count, 4,
        "switch_phi 的 4 条无条件边都应命中真实块假边:\n{region}"
    );
}
