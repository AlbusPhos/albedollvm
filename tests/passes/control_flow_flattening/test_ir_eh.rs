// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_eh.rs

//
// 场景：Itanium EH 采用“岛”设计：pad 块与 invoke 块保留终结符、永不作为 switch case；
// invoke 结果经正常边桥接块落槽；pad 块以 resume 或被改写的普通分支结束；
// 嵌套 invoke 同样桥接；verify 通过。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("@{name}(");
    let at = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let start = ir[..at].rfind("\ndefine ").map_or(0, |i| i + 1);
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

/// pad 块中 landingpad 必须是首条非 PHI 指令。
fn assert_pad_first(region: &str) {
    let pad_at = region.find("landingpad").expect("region 含 landingpad");
    let before = &region[..pad_at];
    let block_start = before.rfind('\n').map_or(0, |i| i + 1);
    for line in before[block_start..].lines() {
        let line = line.trim();
        assert!(
            line.is_empty()
                || line.ends_with(':')
                || line.starts_with(";")
                || line.starts_with('%'),
            "landingpad 前出现非 PHI 指令: {line}\n{region}"
        );
    }
}

/// 提取函数中每个 switch 指令的文本片段（从 `switch i32` 到 `]`）。
fn switch_sections(region: &str) -> Vec<&str> {
    let mut sections = Vec::new();
    let mut rest = region;
    while let Some(pos) = rest.find("switch i32") {
        let segment = &rest[pos..];
        let end = segment.find(']').map_or(segment.len(), |i| i + 1);
        sections.push(&segment[..end]);
        rest = &segment[end..];
    }
    sections
}

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [control_flow_flattening]
        enabled = true
        other_pct = 100
        dispatch = "splitmix64"
    "#;

    let (ir, logs) = common::run_opt("control_flow_flattening", "eh.ll", "cff,verify", toml);

    // 三个 EH 函数都应被平坦化（区域化），而不是整函数跳过。
    for name in ["eh_phi", "eh_cleanup", "eh_nested"] {
        let region = func_region(&ir, name);
        assert!(
            region.contains("cff.loopEntry"),
            "{name} 应被平坦化:\n{region}"
        );
        assert!(!region.contains("跳过"), "{name} 不应输出跳过日志:\n{logs}");
        let sections = switch_sections(region);
        assert!(!sections.is_empty(), "{name} 应包含分发 switch:\n{region}");
        for section in sections {
            assert!(
                section.contains("label %cff.island"),
                "{name} 的 switch 应经由 island trampoline 进入 EH 岛:\n{section}\n{region}"
            );
            assert!(
                !section.contains("label %cff.first"),
                "{name} 的 switch 不得直接指向入口切分岛块:\n{section}\n{region}"
            );
        }
    }

    let phi = func_region(&ir, "eh_phi");
    assert!(
        phi.contains("cff.invoke.bridge"),
        "invoke 应有桥接块:\n{phi}"
    );
    assert!(phi.contains("invoke i32 @sink"), "invoke 应保留:\n{phi}");
    assert!(phi.contains("resume { ptr, i32 }"), "resume 应保留:\n{phi}");
    assert_pad_first(phi);

    let cleanup = func_region(&ir, "eh_cleanup");
    assert!(
        cleanup.contains("resume { ptr, i32 }"),
        "重抛路径应保留:\n{cleanup}"
    );
    assert!(
        cleanup.contains("cff.loopEntry"),
        "清理路径应被平坦化:\n{cleanup}"
    );
    assert_pad_first(cleanup);

    let nested = func_region(&ir, "eh_nested");
    assert_eq!(
        nested.matches("cff.invoke.bridge:").count(),
        1,
        "pad 块内带结果的 invoke 应有桥接:\n{nested}"
    );
    assert!(
        nested.contains("cff.invoke.bridge:                                ; preds = %lp"),
        "桥接块应位于 pad 块之后:\n{nested}"
    );
    assert_pad_first(nested);
}
