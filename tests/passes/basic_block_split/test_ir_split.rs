// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/basic_block_split/test_ir_split.rs

//
// 场景：启用且概率 100% 时，长直块与循环块被纯切分（仅留下无条件 br，
// 不链接谓词桩、不生成垃圾块）；按块门控下含 invoke 的函数仅 landingpad 块
// 与 invoke 块本身不切分，其余块正常切分；过短函数不被切分；全程 verify 通过。

#[path = "../../common/mod.rs"]
mod common;

/// 截取某个函数的 IR 片段（从其 define 到下一个 define 之前）。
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
        [basic_block_split]
        enabled = true
        other_pct = 100
    "#;

    let (ir, logs) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", toml);
    assert!(logs.contains("BasicBlockSplit"), "logs:\n{logs}");
    assert!(logs.contains("共切分"), "应有切分统计日志:\n{logs}");

    // 纯切分不得引入任何不透明谓词 / ghost 状态 / 克隆垃圾块。
    assert!(
        !ir.contains("load atomic volatile i32"),
        "纯切分不应创建 ghost state 加载:\n{ir}"
    );
    assert!(
        !ir.lines().any(|line| line.contains("call i1 @")),
        "纯切分不应链接不透明谓词桩:\n{ir}"
    );
    assert!(
        !ir.contains("__llvm_cfe_blk"),
        "纯切分不应生成克隆垃圾块:\n{ir}"
    );

    let long_straight = func_region(&ir, "long_straight");
    assert!(
        long_straight.contains("bbs.split"),
        "长直块应被切分:\n{long_straight}"
    );

    let loopy = func_region(&ir, "loopy");
    assert!(loopy.contains("bbs.split"), "循环块应被切分:\n{loopy}");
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
        !eh_func[lp_pos..].contains("bbs.split"),
        "landingpad 块不应被切分:\n{}",
        &eh_func[lp_pos..]
    );
    assert!(
        eh_func[..lp_pos].contains("bbs.split"),
        "按块门控下 invoke 的正常后继块应正常切分:\n{eh_func}"
    );

    let small = func_region(&ir, "small");
    assert!(!small.contains("bbs.split"), "过短函数不应被切分:\n{small}");

    let four_inst = func_region(&ir, "four_inst_fn");
    assert!(
        four_inst.contains("bbs.split"),
        "恰好 MIN_BLOCK_INSTS 条可切指令的块应被切分:\n{four_inst}"
    );
}
