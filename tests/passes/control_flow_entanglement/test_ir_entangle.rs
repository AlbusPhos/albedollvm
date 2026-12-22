// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_entangle.rs

//
// 场景：启用且概率 100% 时，函数内无条件 br 被改写为不透明谓词守卫的条件 br；
// landingpad 块按块门控跳过（不当守卫站点或目标）；cfe.ll 的 eh_func 只含
// invoke/landingpad 且无无条件 br，因此不产生守卫边；全程 verify 通过。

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
        other_pct = 100
        uncond_pct = 100
        cond_br_pct = 0
        switch_pct = 0
        invoke_pct = 0
        twin_pct = 0
        real_block_pct = 0
    "#;

    let (ir, logs) = common::run_opt("control_flow_entanglement", "cfe.ll", "cfe,verify", toml);
    assert!(logs.contains("ControlFlowEntanglement"), "logs:\n{logs}");
    assert!(logs.contains("共纠缠"), "应有纠缠统计日志:\n{logs}");

    assert!(
        ir.contains("load atomic volatile i32"),
        "应创建随机命名的函数级 state 全局量并加载:\n{ir}"
    );
    assert!(
        ir.contains("%cfe.pred = call i1 @q"),
        "应链接并随机重命名不透明谓词桩:\n{ir}"
    );
    assert!(
        !ir.contains("_llvm_pred_"),
        "IR 中不应出现原始谓词桩语义符号名:\n{ir}"
    );

    // 恒真/恒假与是否取反均可能改变分支标签顺序；这里验证每条守卫分支
    // 恰有一个假目标（blk_* 新块）与一个真实目标，且不存在退化分支。
    let mut guard_count = 0usize;
    for line in ir.lines() {
        let line = line.trim();
        if !line.starts_with("br i1 %cfe.pred.cmp") {
            continue;
        }
        let targets: Vec<&str> = line.split("label %").skip(1).collect();
        assert_eq!(targets.len(), 2, "守卫分支应有两个目标:\n{line}");
        let fake_flags: Vec<bool> = targets
            .iter()
            .map(|target| target.contains("blk_"))
            .collect();
        assert_ne!(
            fake_flags[0], fake_flags[1],
            "守卫分支应恰有一个假目标:\n{line}"
        );
        guard_count += 1;
    }
    assert!(guard_count > 0, "应至少存在一处不透明谓词守卫分支");

    let branch_chain = func_region(&ir, "branch_chain");
    assert!(
        branch_chain.contains("cfe.pred"),
        "无条件 br 链应由谓词调用守卫:\n{branch_chain}"
    );
    assert!(
        branch_chain.contains("blk_"),
        "应存在垃圾块:\n{branch_chain}"
    );

    let loopy = func_region(&ir, "loopy");
    assert!(loopy.contains("blk_"), "loopy 应被纠缠:\n{loopy}");
    assert!(loopy.contains("phi i32"), "循环 PHI 应保留:\n{loopy}");

    let eh_func = func_region(&ir, "eh_func");
    assert!(
        eh_func.contains("landingpad"),
        "EH 函数原结构应保留:\n{eh_func}"
    );
    let lp_pos = eh_func
        .find("\nlp:")
        .unwrap_or_else(|| panic!("eh_func 应保留 lp 块:\n{eh_func}"));
    assert!(
        !eh_func[lp_pos..].contains("blk_"),
        "landingpad 块不应被注入守卫:\n{}",
        &eh_func[lp_pos..]
    );

    let long_straight = func_region(&ir, "long_straight");
    assert!(
        !long_straight.contains("cfe.pred"),
        "没有无条件 br 的函数不应生成守卫:\n{long_straight}"
    );
}
