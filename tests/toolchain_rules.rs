// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/toolchain_rules.rs

//
// 场景：工具链规则表、rustup 输出解析与候选排序的纯逻辑验证，不依赖本机
// 实际安装的 rustup 工具链。

#[path = "common/mod.rs"]
mod common;

use common::toolchain::{
    InstalledToolchain, LLVM_RUST_RULES, NightlyDate, RustVersion, ToolchainKind, ToolchainProber,
    ToolchainSelection, select_toolchain_from, strip_host_suffix,
};

const N_0402: &str = "nightly-2026-04-02-x86_64-unknown-linux-gnu";
const N_0615: &str = "nightly-2026-06-15-x86_64-unknown-linux-gnu";
const N_0901: &str = "nightly-2026-09-01-x86_64-unknown-linux-gnu";
const N_1205: &str = "nightly-2026-12-05-x86_64-unknown-linux-gnu";
const N_CHANNEL: &str = "nightly-x86_64-unknown-linux-gnu";
const STABLE: &str = "stable-x86_64-unknown-linux-gnu";
const V_192: &str = "1.92-x86_64-unknown-linux-gnu";
const V_198: &str = "1.98.0-x86_64-unknown-linux-gnu";

struct FakeProber {
    entries: Vec<(&'static str, u32, bool)>,
}

impl ToolchainProber for FakeProber {
    fn llvm_major(&mut self, toolchain: &str) -> Option<u32> {
        self.entries
            .iter()
            .find(|(name, _, _)| *name == toolchain)
            .map(|(_, major, _)| *major)
    }

    fn has_rust_src(&mut self, toolchain: &str) -> bool {
        self.entries
            .iter()
            .find(|(name, _, _)| *name == toolchain)
            .is_some_and(|(_, _, has_src)| *has_src)
    }
}

fn select(
    major: u32,
    names: &[&'static str],
    probes: &[(&'static str, u32, bool)],
) -> Option<ToolchainSelection> {
    let rule = LLVM_RUST_RULES.iter().find(|rule| rule.llvm_major == major);
    let installed: Vec<_> = names
        .iter()
        .filter_map(|name| InstalledToolchain::parse_line(name))
        .collect();
    let mut prober = FakeProber {
        entries: probes.to_vec(),
    };
    select_toolchain_from(major, rule, &installed, &mut prober)
}

#[test]
fn run() {
    // ---- 解析与分类 ----
    assert_eq!(RustVersion::parse("1.92"), Some(RustVersion::new(1, 92, 0)));
    assert_eq!(
        RustVersion::parse("1.98.0"),
        Some(RustVersion::new(1, 98, 0))
    );
    assert_eq!(RustVersion::parse("1.98.0.1"), None);
    assert_eq!(RustVersion::parse("1"), None);

    assert_eq!(
        NightlyDate::parse("2026-04-02"),
        Some(NightlyDate::new(2026, 4, 2))
    );
    assert_eq!(NightlyDate::parse("2026-13-01"), None);
    assert_eq!(NightlyDate::parse("2026-04-32"), None);
    assert_eq!(NightlyDate::parse("2026-04-02x"), None);

    let stable =
        InstalledToolchain::parse_line("stable-x86_64-unknown-linux-gnu (default)").unwrap();
    assert_eq!(stable.raw, "stable-x86_64-unknown-linux-gnu");
    assert_eq!(stable.kind, ToolchainKind::ChannelStable);

    let direct = InstalledToolchain::parse_line(V_192).unwrap();
    assert_eq!(
        direct.kind,
        ToolchainKind::DirectVersion(RustVersion::new(1, 92, 0))
    );

    let pinned = InstalledToolchain::parse_line(N_0402).unwrap();
    assert_eq!(
        pinned.kind,
        ToolchainKind::PinnedNightly(NightlyDate::new(2026, 4, 2))
    );

    let custom = InstalledToolchain::parse_line("my-custom-toolchain").unwrap();
    assert_eq!(custom.kind, ToolchainKind::Custom);

    // `rustup` 枚举名带 host triple，写入 `[rust_toolchain]` 前必须剥离。
    let host = "x86_64-unknown-linux-gnu";
    assert_eq!(strip_host_suffix(N_0402, host), "nightly-2026-04-02");
    assert_eq!(strip_host_suffix(V_192, host), "1.92");
    assert_eq!(strip_host_suffix("stable", host), "stable");

    // ---- 规则表覆盖 21 ~ 23，且关键版本落在对应区间内 ----
    let rule21 = LLVM_RUST_RULES
        .iter()
        .find(|rule| rule.llvm_major == 21)
        .expect("缺少 LLVM 21 规则");
    let rule22 = LLVM_RUST_RULES
        .iter()
        .find(|rule| rule.llvm_major == 22)
        .expect("缺少 LLVM 22 规则");
    let rule23 = LLVM_RUST_RULES
        .iter()
        .find(|rule| rule.llvm_major == 23)
        .expect("缺少 LLVM 23 规则");
    for rule in [rule21, rule22, rule23] {
        assert!(!rule.preferred.is_empty());
        assert!(!rule.install_hint.is_empty());
    }
    assert!(
        rule21
            .version_ranges
            .iter()
            .any(|range| range.contains(&RustVersion::new(1, 92, 0)))
    );
    assert!(
        rule22
            .version_ranges
            .iter()
            .any(|range| range.contains(&RustVersion::new(1, 98, 0)))
    );
    assert!(
        rule23
            .version_ranges
            .iter()
            .any(|range| range.contains(&RustVersion::new(1, 100, 1)))
    );
    assert!(
        rule21
            .nightly_ranges
            .iter()
            .any(|range| range.contains(&NightlyDate::new(2025, 12, 1)))
    );
    assert!(
        rule22
            .nightly_ranges
            .iter()
            .any(|range| range.contains(&NightlyDate::new(2026, 6, 15)))
    );
    assert!(
        rule23
            .nightly_ranges
            .iter()
            .any(|range| range.contains(&NightlyDate::new(2026, 12, 5)))
    );

    // ---- LLVM 22：preferred 顺序优先于 Nightly 日期新旧 ----
    let selection = select(
        22,
        &[N_0615, N_0402, V_198],
        &[(N_0402, 22, true), (N_0615, 22, true), (V_198, 22, false)],
    )
    .expect("LLVM 22 应有匹配工具链");
    assert_eq!(selection.name, N_0402);

    // ---- LLVM 22：优先带 rust-src 的候选，即使它排在后面 ----
    let selection = select(
        22,
        &[V_198, N_0615],
        &[(V_198, 22, false), (N_0615, 22, true)],
    )
    .expect("LLVM 22 应有匹配工具链");
    assert_eq!(selection.name, N_0615);
    assert!(selection.has_rust_src);

    // ---- 只有无 rust-src 的匹配项时，返回它并标记 has_rust_src=false ----
    let selection = select(22, &[V_198], &[(V_198, 22, false)]).expect("LLVM 22 应有匹配工具链");
    assert_eq!(selection.name, V_198);
    assert!(!selection.has_rust_src);

    // ---- LLVM 21：`1.92` 与 preferred 中的 `1.92.0` 按版本归一化匹配 ----
    let selection = select(21, &[V_192], &[(V_192, 21, true)]).expect("LLVM 21 应有匹配工具链");
    assert_eq!(selection.name, V_192);

    // ---- LLVM 23：固定 Nightly 优先于滚动通道与 stable ----
    let selection = select(
        23,
        &[STABLE, N_CHANNEL, N_1205],
        &[
            (N_1205, 23, true),
            (N_CHANNEL, 23, true),
            (STABLE, 23, true),
        ],
    )
    .expect("LLVM 23 应有匹配工具链");
    assert_eq!(selection.name, N_1205);

    // ---- 规则区间外的已安装 Nightly 仍可兜底命中 ----
    let selection = select(22, &[N_0901], &[(N_0901, 22, true)]).expect("区间外 Nightly 应可兜底");
    assert_eq!(selection.name, N_0901);
    assert!(
        rule22
            .nightly_ranges
            .iter()
            .all(|range| !range.contains(&NightlyDate::new(2026, 9, 1)))
    );

    // ---- LLVM 不匹配的候选必须被跳过 ----
    assert!(
        select(
            22,
            &[STABLE, V_192],
            &[(STABLE, 23, true), (V_192, 21, true)]
        )
        .is_none()
    );

    // ---- rustup 不可用（installed 为空）时，回退到规则候选名 ----
    let mut prober = FakeProber {
        entries: vec![("1.92.0", 21, true)],
    };
    let selection = select_toolchain_from(21, Some(rule21), &[], &mut prober)
        .expect("规则候选兜底应命中 1.92.0");
    assert_eq!(selection.name, "1.92.0");
}
