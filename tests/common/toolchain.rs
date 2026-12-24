// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/common/toolchain.rs

//! 测试工具链自动探测：[`LLVM_RUST_RULES`] 为候选提供优先级分层，
//! 运行时通过 `rustup` 枚举、`rustc -vV` 实测 LLVM 主版本、`rustc --print sysroot`
//! 优先选择带 `rust-src` 的候选；`-Z build-std` 场景由 [`test_toolchain_for_build_std`]
//! 强制断言 `rust-src`。

use llvm_pass::LLVM_VERSION_MAJOR;
use std::collections::{HashMap, HashSet};
use std::env;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{LazyLock, Mutex};

/// `YYYY-MM-DD` 形式的 Nightly 日期。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct NightlyDate {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl NightlyDate {
    /// 构造 `YYYY-MM-DD` 形式的 Nightly 日期。
    pub const fn new(year: u16, month: u8, day: u8) -> Self {
        Self { year, month, day }
    }

    /// 解析 `YYYY-MM-DD`。
    pub fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split('-');
        let year: u16 = parts.next()?.parse().ok()?;
        let month: u8 = parts.next()?.parse().ok()?;
        let day: u8 = parts.next()?.parse().ok()?;
        if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        Some(Self { year, month, day })
    }
}

/// Rust 发布版本；`1.92` 归一化为 `1.92.0`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RustVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl RustVersion {
    /// 构造 Rust 发布版本号。
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// 解析 `1.92`（视为 `1.92.0`）或 `1.98.0`。
    pub fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split('.');
        let major: u32 = parts.next()?.parse().ok()?;
        let minor: u32 = parts.next()?.parse().ok()?;
        let patch: u32 = match parts.next() {
            Some(part) => part.parse().ok()?,
            None => 0,
        };
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

/// 版本区间 `[start, end)`；`end = None` 表示无上限。
///
/// 上界取下一个 LLVM 版本的起点（半开区间），避免维护 `.99` 之类的魔数上界；
/// 区间只用于候选排序，最终是否匹配仍以 `rustc -vV` 实测的 LLVM 主版本为准。
#[derive(Debug, Clone, Copy)]
pub struct RangeSpec<T> {
    start: T,
    end: Option<T>,
}

impl<T: Ord> RangeSpec<T> {
    /// 构造半开区间 `[start, end)`。
    pub const fn half_open(start: T, end: T) -> Self {
        Self {
            start,
            end: Some(end),
        }
    }

    /// 构造下界区间 `[start, +∞)`。
    pub const fn from(start: T) -> Self {
        Self { start, end: None }
    }

    /// 判断值是否落在区间内。
    pub fn contains(&self, value: &T) -> bool {
        value >= &self.start && self.end.as_ref().is_none_or(|end| value < end)
    }
}

/// 已安装工具链的分类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolchainKind {
    PinnedNightly(NightlyDate),
    DirectVersion(RustVersion),
    ChannelNightly,
    ChannelBeta,
    ChannelStable,
    Custom,
}

/// `rustup toolchain list` 中的一条工具链。
#[derive(Debug, Clone)]
pub struct InstalledToolchain {
    /// 去掉 `(default)` 等状态标记后的完整名称，可直接传给 `rustc +<raw>`。
    pub raw: String,
    pub kind: ToolchainKind,
}

impl InstalledToolchain {
    /// 解析一行 `rustup toolchain list` 输出（去掉 `(default)` 等状态标记）。
    pub fn parse_line(line: &str) -> Option<Self> {
        let raw = line.split_whitespace().next()?.trim();
        if raw.is_empty() {
            return None;
        }
        Some(Self {
            raw: raw.to_owned(),
            kind: Self::classify(raw),
        })
    }

    fn classify(raw: &str) -> ToolchainKind {
        if let Some(rest) = raw.strip_prefix("nightly-") {
            if rest.len() >= 10
                && (rest.len() == 10 || rest.as_bytes()[10] == b'-')
                && let Some(date) = NightlyDate::parse(&rest[..10])
            {
                return ToolchainKind::PinnedNightly(date);
            }
            return ToolchainKind::ChannelNightly;
        }
        if raw == "nightly" {
            return ToolchainKind::ChannelNightly;
        }
        if raw == "stable" || raw.starts_with("stable-") {
            return ToolchainKind::ChannelStable;
        }
        if raw == "beta" || raw.starts_with("beta-") {
            return ToolchainKind::ChannelBeta;
        }

        let version_part = raw.split('-').next().unwrap_or(raw);
        if let Some(version) = RustVersion::parse(version_part) {
            return ToolchainKind::DirectVersion(version);
        }
        ToolchainKind::Custom
    }
}

/// 单个 LLVM 主版本对应的 Rust 工具链映射规则。
pub struct LlvmToolchainRule {
    pub llvm_major: u32,
    /// 优先候选（按声明顺序），通常与 CI 固定的工具链一致。
    pub preferred: &'static [&'static str],
    /// 支持的 Rust 发布版本区间。
    pub version_ranges: &'static [RangeSpec<RustVersion>],
    /// 支持的 Nightly 日期区间。
    pub nightly_ranges: &'static [RangeSpec<NightlyDate>],
    /// 无匹配工具链时提示用户安装的目标。
    pub install_hint: &'static str,
}

use NightlyDate as D;
use RustVersion as V;

/// LLVM 21 ~ 23 的 Rust 工具链规则表。
///
/// 区间只影响候选的优先级分层，区间外候选仍可兜底命中；最终是否匹配
/// 以 `rustc -vV` 实测的 LLVM 主版本为准。
pub const LLVM_RUST_RULES: &[LlvmToolchainRule] = &[
    LlvmToolchainRule {
        llvm_major: 21,
        preferred: &["1.92.0", "1.92", "nightly-2025-12-01"],
        version_ranges: &[RangeSpec::half_open(V::new(1, 90, 0), V::new(1, 95, 0))],
        nightly_ranges: &[RangeSpec::half_open(
            D::new(2025, 7, 16),
            D::new(2026, 2, 11),
        )],
        install_hint: "1.92.0",
    },
    LlvmToolchainRule {
        llvm_major: 22,
        preferred: &["nightly-2026-04-02", "1.98.0", "nightly-2026-06-15"],
        version_ranges: &[RangeSpec::half_open(V::new(1, 95, 0), V::new(1, 100, 0))],
        nightly_ranges: &[RangeSpec::half_open(
            D::new(2026, 2, 11),
            D::new(2026, 8, 21),
        )],
        install_hint: "nightly-2026-04-02",
    },
    LlvmToolchainRule {
        llvm_major: 23,
        preferred: &["nightly-2026-12-05", "nightly", "1.100.1", "stable"],
        version_ranges: &[RangeSpec::from(V::new(1, 100, 0))],
        nightly_ranges: &[RangeSpec::from(D::new(2026, 8, 21))],
        install_hint: "nightly-2026-12-05",
    },
];

/// 工具链探测接口；测试可注入假实现。
pub trait ToolchainProber {
    fn llvm_major(&mut self, toolchain: &str) -> Option<u32>;
    fn has_rust_src(&mut self, toolchain: &str) -> bool;
}

/// 最终选中的工具链。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainSelection {
    pub name: String,
    pub llvm_major: u32,
    pub has_rust_src: bool,
}

/// `rustup toolchain list` 枚举结果；rustup 不可用时返回空列表。
pub fn list_installed_toolchains() -> Vec<InstalledToolchain> {
    let Ok(output) = Command::new("rustup")
        .args(["toolchain", "list"])
        .env("NO_COLOR", "1")
        .env("RUSTUP_TERM_COLOR", "never")
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .filter_map(InstalledToolchain::parse_line)
        .collect()
}

/// 返回与 `llvm_major` 匹配的工具链；优先 `rust-src`，其次保留首个匹配项。
///
/// `installed` 为空时（rustup 不可用）回退到规则表中的候选名称。
pub fn select_toolchain_from(
    llvm_major: u32,
    rule: Option<&LlvmToolchainRule>,
    installed: &[InstalledToolchain],
    prober: &mut dyn ToolchainProber,
) -> Option<ToolchainSelection> {
    let mut candidates = if installed.is_empty() {
        rule.map(fallback_candidates).unwrap_or_default()
    } else {
        build_candidates(installed, rule)
    };
    candidates.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| match a.tier {
                1 | 2 | 5 | 6 => b.order.cmp(&a.order),
                _ => a.order.cmp(&b.order),
            })
            .then_with(|| a.raw.cmp(&b.raw))
    });

    let mut fallback = None;
    for candidate in &candidates {
        if prober.llvm_major(&candidate.raw) != Some(llvm_major) {
            continue;
        }
        let has_rust_src = prober.has_rust_src(&candidate.raw);
        let selection = ToolchainSelection {
            name: candidate.raw.clone(),
            llvm_major,
            has_rust_src,
        };
        if has_rust_src {
            return Some(selection);
        }
        if fallback.is_none() {
            fallback = Some(selection);
        }
    }
    fallback
}

/// 返回与当前插件 LLVM 主版本匹配的 Rust 工具链，用于测试 Cargo 构建与 `rs2ir` IR 生成。
///
/// 优先使用 `OLLVM_TEST_TOOLCHAIN` 环境变量（会校验 LLVM 主版本）；否则通过
/// `rustup toolchain list` 枚举并按规则表排序探测。返回值已去掉 host triple，
/// 可直接写入 `[rust_toolchain] toolchain`。
///
/// # Panics
/// 不支持的 LLVM 主版本、无法找到匹配工具链，或 `OLLVM_TEST_TOOLCHAIN` 主版本不匹配 / 无法执行时 panic。
pub fn test_toolchain() -> &'static str {
    select().name.as_str()
}

/// 返回用于 `-Z build-std` 的工具链；缺少 `rust-src` 时给出明确安装提示。
///
/// # Panics
/// 同 [`test_toolchain`]，且选中的工具链未检测到 `rust-src` 时 panic。
pub fn test_toolchain_for_build_std() -> &'static str {
    let selection = select();
    assert!(
        selection.has_rust_src,
        "工具链 `{}` 匹配 LLVM {}，但未检测到 rust-src 组件；`-Z build-std` 需要该组件。\n\
         请执行: rustup component add rust-src --toolchain {}\n\
         或设置 OLLVM_TEST_TOOLCHAIN 指向已安装 rust-src 的工具链。",
        selection.name, selection.llvm_major, selection.name
    );
    selection.name.as_str()
}

/// 去掉 rustup 工具链名末尾的 host triple（如
/// `nightly-2026-04-02-x86_64-unknown-linux-gnu` → `nightly-2026-04-02`）。
pub fn strip_host_suffix(name: &str, host: &str) -> String {
    name.strip_suffix(&format!("-{host}"))
        .unwrap_or(name)
        .to_owned()
}

fn normalize_selection_name(mut selection: ToolchainSelection) -> ToolchainSelection {
    static HOST: LazyLock<Option<String>> = LazyLock::new(|| {
        let output = Command::new("rustc").arg("-vV").output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines().find_map(|line| {
            line.strip_prefix("host: ")
                .map(|host| host.trim().to_owned())
        })
    });
    if let Some(host) = HOST.as_deref() {
        selection.name = strip_host_suffix(&selection.name, host);
    }
    selection
}

fn select() -> &'static ToolchainSelection {
    static SELECTION: LazyLock<ToolchainSelection> = LazyLock::new(|| {
        if let Ok(explicit) = env::var("OLLVM_TEST_TOOLCHAIN") {
            let explicit = explicit.trim();
            if !explicit.is_empty() {
                let selection = normalize_selection_name(validate_explicit(explicit));
                if !selection.has_rust_src {
                    eprintln!(
                        "[warn] 工具链 `{}` 匹配 LLVM {}，但未检测到 rust-src；\
                         `-Z build-std` 测试将失败。可执行: rustup component add rust-src --toolchain {}",
                        selection.name, selection.llvm_major, selection.name
                    );
                }
                return selection;
            }
        }

        let rule = LLVM_RUST_RULES
            .iter()
            .find(|rule| rule.llvm_major == LLVM_VERSION_MAJOR)
            .unwrap_or_else(|| {
                panic!("不支持的 LLVM 主版本: {LLVM_VERSION_MAJOR}（仅支持 21 ~ 23）")
            });
        let installed = list_installed_toolchains();
        let mut prober = RealProber::default();

        if let Some(selection) =
            select_toolchain_from(LLVM_VERSION_MAJOR, Some(rule), &installed, &mut prober)
        {
            let selection = normalize_selection_name(selection);
            if !selection.has_rust_src {
                eprintln!(
                    "[warn] 工具链 `{}` 匹配 LLVM {}，但未检测到 rust-src；\
                     `-Z build-std` 测试将失败。可执行: rustup component add rust-src --toolchain {}",
                    selection.name, selection.llvm_major, selection.name
                );
            }
            return selection;
        }

        let summary = if installed.is_empty() {
            "（未从 rustup 枚举到已安装工具链）".to_owned()
        } else {
            installed
                .iter()
                .map(|toolchain| {
                    let llvm_major = prober.llvm_major(&toolchain.raw);
                    let has_rust_src = llvm_major == Some(LLVM_VERSION_MAJOR)
                        && prober.has_rust_src(&toolchain.raw);
                    format!(
                        "{} (LLVM {}, rust-src {})",
                        toolchain.raw,
                        llvm_major
                            .map(|major| major.to_string())
                            .unwrap_or_else(|| "?".to_owned()),
                        if has_rust_src {
                            "已安装"
                        } else {
                            "缺失/未探测"
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        panic!(
            "未找到与 LLVM {LLVM_VERSION_MAJOR} 匹配的 Rust 工具链。\n\
             本机已安装: {summary}\n\
             请安装匹配工具链与 rust-src:\n  \
             rustup toolchain install {} --profile minimal --component rust-src\n\
             或通过环境变量显式指定 OLLVM_TEST_TOOLCHAIN（需与 LLVM 主版本一致）。",
            rule.install_hint
        );
    });
    &SELECTION
}

fn validate_explicit(toolchain: &str) -> ToolchainSelection {
    match probe_llvm_major(toolchain) {
        Some(llvm_major) if llvm_major == LLVM_VERSION_MAJOR => ToolchainSelection {
            name: toolchain.to_owned(),
            llvm_major,
            has_rust_src: detect_rust_src(toolchain),
        },
        Some(llvm_major) => panic!(
            "OLLVM_TEST_TOOLCHAIN={toolchain} 的 LLVM 主版本为 {llvm_major}，\
             与插件要求的 LLVM {LLVM_VERSION_MAJOR} 不匹配"
        ),
        None => {
            panic!("OLLVM_TEST_TOOLCHAIN={toolchain} 未安装或无法执行 `rustc +{toolchain} -vV`")
        }
    }
}

#[derive(Debug)]
struct Candidate {
    raw: String,
    tier: u8,
    order: u64,
}

fn build_candidates(
    installed: &[InstalledToolchain],
    rule: Option<&LlvmToolchainRule>,
) -> Vec<Candidate> {
    let mut candidates = Vec::with_capacity(installed.len());
    let mut seen = HashSet::new();
    for toolchain in installed {
        if !seen.insert(toolchain.raw.as_str()) {
            continue;
        }
        candidates.push(candidate_for(toolchain, rule));
    }
    candidates
}

fn fallback_candidates(rule: &LlvmToolchainRule) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for (index, name) in rule
        .preferred
        .iter()
        .copied()
        .chain(std::iter::once(rule.install_hint))
        .enumerate()
    {
        if seen.insert(name) {
            candidates.push(Candidate {
                raw: name.to_owned(),
                tier: 0,
                order: index as u64,
            });
        }
    }
    candidates
}

fn candidate_for(toolchain: &InstalledToolchain, rule: Option<&LlvmToolchainRule>) -> Candidate {
    if let Some(rule) = rule
        && let Some(position) = rule
            .preferred
            .iter()
            .position(|name| preferred_matches(name, toolchain))
    {
        return Candidate {
            raw: toolchain.raw.clone(),
            tier: 0,
            order: position as u64,
        };
    }

    let (tier, order) = match &toolchain.kind {
        ToolchainKind::PinnedNightly(date) => {
            let in_range = rule
                .is_some_and(|rule| rule.nightly_ranges.iter().any(|range| range.contains(date)));
            (if in_range { 1 } else { 5 }, nightly_key(*date))
        }
        ToolchainKind::DirectVersion(version) => {
            let in_range = rule.is_some_and(|rule| {
                rule.version_ranges
                    .iter()
                    .any(|range| range.contains(version))
            });
            (if in_range { 2 } else { 6 }, version_key(*version))
        }
        ToolchainKind::ChannelNightly => (3, 0),
        ToolchainKind::ChannelBeta => (3, 1),
        ToolchainKind::ChannelStable => (3, 2),
        ToolchainKind::Custom => (4, 0),
    };
    Candidate {
        raw: toolchain.raw.clone(),
        tier,
        order,
    }
}

fn preferred_matches(preferred: &str, toolchain: &InstalledToolchain) -> bool {
    let Some(preferred) = InstalledToolchain::parse_line(preferred) else {
        return false;
    };
    match (&preferred.kind, &toolchain.kind) {
        (ToolchainKind::PinnedNightly(a), ToolchainKind::PinnedNightly(b)) => a == b,
        (ToolchainKind::DirectVersion(a), ToolchainKind::DirectVersion(b)) => a == b,
        (ToolchainKind::ChannelNightly, ToolchainKind::ChannelNightly)
        | (ToolchainKind::ChannelBeta, ToolchainKind::ChannelBeta)
        | (ToolchainKind::ChannelStable, ToolchainKind::ChannelStable) => true,
        _ => false,
    }
}

fn nightly_key(date: NightlyDate) -> u64 {
    u64::from(date.year) * 10_000 + u64::from(date.month) * 100 + u64::from(date.day)
}

fn version_key(version: RustVersion) -> u64 {
    // major / minor / patch 各占 20 位，实际版本号远小于该上限。
    (u64::from(version.major) << 40) | (u64::from(version.minor) << 20) | u64::from(version.patch)
}

fn probe_llvm_major(toolchain: &str) -> Option<u32> {
    let output = Command::new("rustc")
        .arg(format!("+{toolchain}"))
        .arg("-vV")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().find_map(|line| {
        let version = line.strip_prefix("LLVM version: ")?;
        version.split('.').next()?.parse().ok()
    })
}

fn detect_rust_src(toolchain: &str) -> bool {
    let Ok(output) = Command::new("rustc")
        .arg(format!("+{toolchain}"))
        .args(["--print", "sysroot"])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let sysroot = String::from_utf8_lossy(&output.stdout);
    let sysroot = sysroot.trim();
    !sysroot.is_empty()
        && PathBuf::from(sysroot)
            .join("lib/rustlib/src/rust/library/Cargo.toml")
            .is_file()
}

/// `(toolchain, target)` → 目标标准库是否已安装。
static TARGET_STD_CACHE: LazyLock<Mutex<HashMap<(String, String), bool>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 指定工具链是否已为目标安装标准库（`<target-libdir>` 中存在 `libstd-*.rlib`）。
///
/// 结果按 `(toolchain, target)` 进程内缓存：同一测试进程会对多个用例重复探测，
/// 而每次探测都要启动一次 `rustc`。
pub fn target_std_installed(toolchain: &str, target: &str) -> bool {
    let key = (toolchain.to_owned(), target.to_owned());
    {
        let cache = TARGET_STD_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(installed) = cache.get(&key) {
            return *installed;
        }
    }
    let installed = probe_target_std(toolchain, target);
    TARGET_STD_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, installed);
    installed
}

/// `rustc --print target-libdir` 只计算路径而不检查安装状态，必须实际检查目录内容。
fn probe_target_std(toolchain: &str, target: &str) -> bool {
    let Ok(output) = Command::new("rustc")
        .arg(format!("+{toolchain}"))
        .args(["--print", "target-libdir", "--target", target])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let libdir = String::from_utf8_lossy(&output.stdout);
    let libdir = libdir.trim();
    if libdir.is_empty() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(libdir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        name.starts_with("libstd-") && name.ends_with(".rlib")
    })
}

#[derive(Default)]
struct RealProber {
    llvm: HashMap<String, Option<u32>>,
    rust_src: HashMap<String, bool>,
}

impl ToolchainProber for RealProber {
    fn llvm_major(&mut self, toolchain: &str) -> Option<u32> {
        if let Some(cached) = self.llvm.get(toolchain) {
            return *cached;
        }
        let result = probe_llvm_major(toolchain);
        self.llvm.insert(toolchain.to_owned(), result);
        result
    }

    fn has_rust_src(&mut self, toolchain: &str) -> bool {
        if let Some(cached) = self.rust_src.get(toolchain) {
            return *cached;
        }
        let result = detect_rust_src(toolchain);
        self.rust_src.insert(toolchain.to_owned(), result);
        result
    }
}
