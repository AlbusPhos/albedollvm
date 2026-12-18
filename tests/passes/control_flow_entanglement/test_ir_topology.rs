// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_entanglement/test_ir_topology.rs

//
// 场景：内部固定 rich 假块拓扑（1..=3 垃圾块、多出口 60%、假回边 30%、
// 随机打散布局）在大量独立受守卫边上应生成多后继假块、至少两个真实出口
// 与静态环，且所有条件分支两个目标互不相同；全程 verify 通过。

#[path = "../../common/mod.rs"]
mod common;

use std::collections::{BTreeMap, BTreeSet};

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i32 @{name}(");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

/// 解析函数 IR 的基本块后继图（只处理分支/switch 中的 `label %`）。
fn parse_cfg(region: &str) -> BTreeMap<String, Vec<String>> {
    let mut cfg: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for raw in region.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('}') {
            continue;
        }
        if let Some(colon) = line.find(':')
            && !line.starts_with('%')
            && !line[..colon].contains(' ')
            && !line[..colon].contains('(')
        {
            let label = line[..colon].trim();
            if !label.is_empty() {
                current = Some(label.to_owned());
                cfg.entry(label.to_owned()).or_default();
                continue;
            }
        }
        if let Some(block) = current.as_ref() {
            let mut rest = line;
            while let Some(pos) = rest.find("label %") {
                let after = &rest[pos + "label %".len()..];
                let end = after
                    .find(|ch: char| ch.is_whitespace() || matches!(ch, ',' | ']' | ')' | ';'))
                    .unwrap_or(after.len());
                let target = &after[..end];
                if !target.is_empty() {
                    let entry = cfg.entry(block.clone()).or_default();
                    if !entry.iter().any(|existing| existing == target) {
                        entry.push(target.to_owned());
                    }
                }
                rest = &after[end..];
            }
        }
    }
    cfg
}

fn has_cycle(cfg: &BTreeMap<String, Vec<String>>, start: &str) -> bool {
    fn dfs(
        cfg: &BTreeMap<String, Vec<String>>,
        node: &str,
        visiting: &mut BTreeSet<String>,
        visited: &mut BTreeSet<String>,
    ) -> bool {
        if visiting.contains(node) {
            return true;
        }
        if visited.contains(node) {
            return false;
        }
        visiting.insert(node.to_owned());
        if let Some(succs) = cfg.get(node) {
            for succ in succs {
                if dfs(cfg, succ, visiting, visited) {
                    return true;
                }
            }
        }
        visiting.remove(node);
        visited.insert(node.to_owned());
        false
    }
    dfs(cfg, start, &mut BTreeSet::new(), &mut BTreeSet::new())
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

    let (ir, _logs) = common::run_opt(
        "control_flow_entanglement",
        "cfe_topology.ll",
        "cfe,verify",
        toml,
    );

    let many_edges = func_region(&ir, "many_edges");

    // 1) 不存在退化条件分支（两侧目标相同）。
    for line in ir.lines() {
        let line = line.trim();
        if !line.starts_with("br i1 ") || !line.contains("%cfe.gbg.cond") {
            continue;
        }
        let targets: Vec<&str> = line
            .split("label %")
            .skip(1)
            .map(|target| {
                target
                    .split(|ch: char| ch.is_whitespace() || ch == ',')
                    .next()
                    .unwrap_or("")
            })
            .collect();
        if targets.len() == 2 {
            assert_ne!(targets[0], targets[1], "假块条件分支存在相同目标:\n{line}");
        }
    }

    // 2) 假块簇应产生多后继、至少两个不同真实出口，并形成静态环。
    let cfg = parse_cfg(many_edges);
    let blk_labels: Vec<&String> = cfg
        .keys()
        .filter(|label| label.starts_with("__llvm_cfe_blk"))
        .collect();
    assert!(
        blk_labels.len() >= 40,
        "应生成大量克隆假块，实际 {} 个:\n{many_edges}",
        blk_labels.len()
    );
    let mut real_exits: BTreeSet<&str> = BTreeSet::new();
    let mut multi_succ = false;
    for label in &blk_labels {
        if let Some(succs) = cfg.get(*label) {
            if succs.len() >= 2 {
                multi_succ = true;
            }
            for succ in succs {
                if !succ.starts_with("__llvm_cfe_blk") {
                    real_exits.insert(succ.as_str());
                }
            }
        }
    }
    assert!(multi_succ, "假块簇应存在多后继假块:\n{many_edges}");
    assert!(
        real_exits.len() >= 2,
        "rich 拓扑下假块簇应连接至少两个不同真实块，实际 {:?}:\n{many_edges}",
        real_exits
    );
    let any_cycle = blk_labels
        .iter()
        .any(|label| has_cycle(&cfg, label.as_str()));
    assert!(any_cycle, "假块簇应形成静态环:\n{many_edges}");
}
