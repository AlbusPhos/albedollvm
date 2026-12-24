// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/rust_toolchain.rs

//! `[rust_toolchain]` 配置：rs2ir 使用的 Rust 工具链、目标、构建目录、分配器与堆大小校验。
//!
//! 字段默认值、别名与归一规则见 `docs/configuration.md`；校验只在 `finalize()` 中告警并就地修正。

use super::TAG;
use crate::pwarn;
use regex::Regex;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// 合法工具链名（校验前先裁剪空白并剥离最多一个前导 `+`）：
/// 安全字符集 `[A-Za-z0-9._-]{1,64}`，剥离后首字符不得为 `-` / `.`，末字符不得为 `.`，
/// 并直接拒绝 `.` 与 `..`。
///
/// 允许自定义工具链名（如 `my-toolchain`），是否存在由 `rustup` / `rustc` 在运行期裁决。
/// 字符集与长度限制保证名称可作为单个 argv 传给 `cargo +<toolchain>`，不会引入选项前缀或路径段；
/// 名称始终以单个 argv 传递，不拼进 shell。
static TOOLCHAIN_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    // 首字符不含 `.`，末字符不含 `.`；中间仍允许 `.`（`1.98.0`）。
    Regex::new(r"^[A-Za-z0-9_](?:[A-Za-z0-9._-]{0,62}[A-Za-z0-9_-])?$")
        .expect("内置 TOOLCHAIN_REGEX 正则编译失败")
});

/// 合法 Target Triple（2~4 段，如 `x86_64-unknown-linux-gnu`）。
///
/// 架构段允许 `.`（`thumbv8m.main` / `thumbv8m.base`）；路径分隔符不在字符集内。
static TARGET_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-zA-Z][a-zA-Z0-9_.]*(?:-[a-zA-Z][a-zA-Z0-9_.]*){1,3}$")
        .expect("内置 TARGET_REGEX 正则编译失败")
});

/// `[rust_toolchain]` 顶层配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RustToolchainConfig {
    /// 用于 `rs2ir` 动态生成 LLVM IR 的 Rust 工具链版本（LLVM 主版本必须与
    /// 当前启用的 `llvm*` 特性 / `llvm_pass::LLVM_VERSION_MAJOR` 一致）；可带首尾空白
    /// 与单个前导 `+`，校验前裁剪/剥离。
    pub toolchain: String,
    /// 可选：目标平台三元组（`--target`）
    pub target: Option<String>,
    /// 必须是当前宿主平台支持的绝对路径（非 Windows 仅 POSIX；Windows 额外支持盘符 / UNC），
    /// 不得包含 NUL、空段或 `.` / `..` 段；空格、非 ASCII 与 `+` / `@` 等普通字符允许；
    /// 非法时回退默认临时目录（`/tmp/albedollvm/...` 或 `C:\albedollvm\...`）；
    /// 默认是临时目录下的 `albedollvm/target_YYYY_MM_DD`（别名 `build_dir`）。
    #[serde(alias = "build_dir")]
    pub target_dir: String,
    /// 可选：内存分配器策略（`"talc"` | `"libc"` | `"std"`），默认 `"talc"`
    pub allocator: Allocator,
    /// 可选：`talc` 分配器的静态堆空间大小（单位：字节，亦支持别名 `heap_size`），默认 4 MiB (`4_194_304`)
    #[serde(alias = "heap_size")]
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub talc_heap_size: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Allocator {
    #[default]
    Talc,
    Libc,
    Std,
}

impl Default for RustToolchainConfig {
    fn default() -> Self {
        Self {
            toolchain: "stable".to_owned(),
            target: None,
            target_dir: default_target_dir(),
            allocator: Allocator::default(),
            talc_heap_size: Self::DEFAULT_TALC_HEAP_SIZE,
        }
    }
}

impl RustToolchainConfig {
    /// 允许配置的最小 `talc` 静态堆大小：4 KiB
    pub const MIN_TALC_HEAP_SIZE: usize = 4 * 1024;
    /// 允许配置的最大 `talc` 静态堆大小：1 GiB
    pub const MAX_TALC_HEAP_SIZE: usize = 1024 * 1024 * 1024;
    /// 默认的 `talc` 静态堆大小：4 MiB
    pub const DEFAULT_TALC_HEAP_SIZE: usize = 4 * 1024 * 1024;

    pub(super) fn finalize(&mut self) {
        let trimmed_raw = self.toolchain.trim();
        if trimmed_raw.is_empty() {
            pwarn!(
                TAG,
                "[rust_toolchain] toolchain 为空或仅含空白，已回退为 'stable'。"
            );
            self.toolchain = "stable".to_owned();
        } else {
            let trimmed_tc = trimmed_raw.strip_prefix('+').unwrap_or(trimmed_raw);
            if !Self::is_valid_toolchain(trimmed_tc) {
                let fallback = "stable".to_owned();
                pwarn!(
                    TAG,
                    "[rust_toolchain] toolchain（长度 {} 字节）未通过工具链名校验（允许首尾空白与单个前导 `+` 并在校验前剥离；其余须为 [A-Za-z0-9._-]，最长 64 字节，首字符不得为 `-` / `.`，末字符不得为 `.`，且不得为 `.` / `..`），已回退为 '{}'。",
                    self.toolchain.len(),
                    fallback
                );
                self.toolchain = fallback;
            } else if trimmed_tc.len() != self.toolchain.len() {
                self.toolchain = trimmed_tc.to_owned();
            }
        }

        if let Some(raw_target) = &self.target {
            let trimmed_target = raw_target.trim();
            if trimmed_target.is_empty() {
                self.target = None;
            } else if !Self::is_valid_target(trimmed_target) {
                let fallback = None;
                pwarn!(
                    TAG,
                    "[rust_toolchain] target（长度 {} 字节）未通过目标三元组校验（正则、通道前缀与路径段约束），已回退为 {:?}。",
                    raw_target.len(),
                    fallback
                );
                self.target = fallback;
            } else if trimmed_target.len() != raw_target.len() {
                self.target = Some(trimmed_target.to_owned());
            }
        }

        let trimmed_dir = self.target_dir.trim();
        let normalized_dir = normalize_absolute_target_dir(trimmed_dir);
        if normalized_dir
            .as_deref()
            .is_none_or(|dir| !Self::is_valid_target_dir(dir))
        {
            let fallback = default_target_dir();
            if !trimmed_dir.is_empty() {
                pwarn!(
                    TAG,
                    "[rust_toolchain] target_dir（长度 {} 字节）未通过构建目录安全校验（须为当前宿主平台支持的绝对路径，不得包含 NUL、空段或 `.` / `..` 段），已回退为默认临时目录。",
                    self.target_dir.len()
                );
            }
            self.target_dir = fallback;
        } else if let Some(normalized_dir) = normalized_dir
            && normalized_dir != self.target_dir
        {
            self.target_dir = normalized_dir;
        }

        if !Self::is_valid_talc_heap_size(self.talc_heap_size) {
            let fallback = Self::DEFAULT_TALC_HEAP_SIZE;
            pwarn!(
                TAG,
                "[rust_toolchain] talc_heap_size = {} 超出安全范围（{} ~ {} 字节），已回退为 {}。",
                self.talc_heap_size,
                Self::MIN_TALC_HEAP_SIZE,
                Self::MAX_TALC_HEAP_SIZE,
                fallback
            );
            self.talc_heap_size = fallback;
        }
    }

    /// 获取已通过校验的工具链版本标识符（不含前导 `+`，如 `"1.98.0"`）
    #[inline]
    pub fn toolchain(&self) -> &str {
        &self.toolchain
    }

    /// 获取已通过校验的目标三元组（如 `Some("x86_64-unknown-linux-gnu")`）
    #[inline]
    pub fn target(&self) -> Option<&str> {
        self.target.as_deref()
    }

    /// 获取已通过校验的绝对构建目录（默认是临时目录下按日期区分的 `albedollvm/target_YYYY_MM_DD`）
    #[inline]
    pub fn target_dir(&self) -> &str {
        &self.target_dir
    }

    /// 获取已通过校验的分配器类型（`"talc"` | `"libc"` | `"std"`）
    #[inline]
    pub fn allocator(&self) -> Allocator {
        self.allocator
    }

    /// 获取已通过校验的 `talc` 静态堆空间大小（单位：字节，默认 4 MiB）
    #[inline]
    pub fn talc_heap_size(&self) -> usize {
        self.talc_heap_size
    }

    /// 获取供 `cargo +<toolchain>` 或 `rustc +<toolchain>` 使用的参数
    #[inline]
    pub fn plus_arg(&self) -> String {
        format!("+{}", self.toolchain)
    }

    /// 校验是否为合法工具链名（安全字符集，1~64 字节；拒绝 `.` / `..` 与首尾 `.`）
    #[inline]
    pub fn is_valid_toolchain(s: &str) -> bool {
        s != "."
            && s != ".."
            && !s.starts_with('.')
            && !s.ends_with('.')
            && TOOLCHAIN_REGEX.is_match(s)
    }

    /// 校验是否为合法的 Target Triple（严格排除通道名前缀，且不含整体 `.` / `..` 段）
    #[inline]
    pub fn is_valid_target(s: &str) -> bool {
        !s.starts_with("stable-")
            && !s.starts_with("beta-")
            && !s.starts_with("nightly-")
            && TARGET_REGEX.is_match(s)
            && s.split('-')
                .all(|segment| segment != "." && segment != "..")
    }

    /// 校验是否为当前宿主平台支持的绝对路径（非 Windows 仅 POSIX；Windows 额外支持盘符 / UNC）。
    ///
    /// 按 [`Path`] 语义判定绝对性，并要求根之下至少一个路径段，且不含 NUL、空段与 `.` / `..` 段；
    /// 空格、非 ASCII 等普通字符允许。
    #[inline]
    pub fn is_valid_target_dir(s: &str) -> bool {
        target_dir_segments(s).is_some_and(|segments| {
            !segments.is_empty()
                && segments
                    .iter()
                    .all(|segment| !segment.is_empty() && *segment != "." && *segment != "..")
        })
    }

    /// 校验是否为合法的分配器选项（`"talc"` | `"libc"` | `"std"`）
    #[inline]
    pub fn is_valid_allocator(s: &str) -> bool {
        matches!(s, "talc" | "libc" | "std")
    }

    /// 校验是否为合法的 `talc` 堆大小（`4 KiB <= size <= 1 GiB`）
    #[inline]
    pub fn is_valid_talc_heap_size(size: usize) -> bool {
        (Self::MIN_TALC_HEAP_SIZE..=Self::MAX_TALC_HEAP_SIZE).contains(&size)
    }
}

fn default_target_dir() -> String {
    let day = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() / 86_400)
        .unwrap_or(0);
    // Howard Hinnant 的 Unix 天数转公历算法。
    let z = i64::try_from(day).unwrap_or(i64::MAX) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    let date_dir = format!("target_{year:04}_{month:02}_{day:02}");
    let candidate = std::env::temp_dir()
        .join("albedollvm")
        .join(&date_dir)
        .to_string_lossy()
        .into_owned();
    if RustToolchainConfig::is_valid_target_dir(&candidate) {
        return candidate;
    }
    // `temp_dir()` 不是当前宿主支持的合法绝对路径（或含空段 / `.` / `..` / NUL）时回退固定路径。
    if cfg!(windows) {
        format!(r"C:\albedollvm\{date_dir}")
    } else {
        format!("/tmp/albedollvm/{date_dir}")
    }
}

/// 绝对路径根前缀（POSIX `/`、Windows 盘符 `C:\` 或 UNC `\\server\share\`）的字节长度；
/// 非绝对路径返回 `None`。
fn target_dir_root_len(path: &str) -> Option<usize> {
    if !Path::new(path).is_absolute() {
        return None;
    }
    Some(
        Path::new(path)
            .components()
            .take_while(|component| {
                matches!(
                    component,
                    std::path::Component::Prefix(_) | std::path::Component::RootDir
                )
            })
            .map(|component| component.as_os_str().len())
            .sum(),
    )
}

/// 去除绝对路径末尾的平台分隔符；根路径或不满足“至少一个路径段”校验的路径返回 `None`。
/// 实现循环移除尾随分隔符，合法输入至少保留一个根外路径段。
fn normalize_absolute_target_dir(path: &str) -> Option<String> {
    let root_len = target_dir_root_len(path)?;
    if !RustToolchainConfig::is_valid_target_dir(path) {
        return None;
    }
    let is_separator = |ch: char| {
        if cfg!(windows) {
            matches!(ch, '/' | '\\')
        } else {
            ch == '/'
        }
    };
    let mut end = path.len();
    while end > root_len {
        let last = path[..end].chars().next_back()?;
        if !is_separator(last) {
            break;
        }
        end -= last.len_utf8();
    }
    Some(path[..end].to_owned())
}

/// 返回绝对路径根之后的普通路径段（保留空段与 `.` / `..`，交由调用方校验）；
/// 含 NUL 或无法识别为受支持的绝对路径时返回 `None`。
fn target_dir_segments(path: &str) -> Option<Vec<&str>> {
    if path.is_empty() || path.contains('\0') {
        return None;
    }
    let root_len = target_dir_root_len(path)?;
    let rest = &path[root_len..];
    let is_separator = |ch: char| {
        if cfg!(windows) {
            matches!(ch, '/' | '\\')
        } else {
            ch == '/'
        }
    };
    let mut segments: Vec<&str> = rest.split(is_separator).collect();
    // 末尾单个分隔符表示目录本身，不算空段；中间空段（`a//b`）保留给调用方拒绝。
    if segments.last() == Some(&"") {
        segments.pop();
    }
    Some(segments)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::conf::remove_leak::RemoveLeakConfig;

    #[test]
    fn test_valid_toolchains() {
        let valid_cases = [
            "1.98.0",
            "1.98",
            "stable",
            "beta",
            "nightly",
            "nightly-2026-04-02",
            "+nightly-2026-04-02",
            // 自定义工具链名：只要满足安全字符集即可，存在性由 rustup 运行期裁决。
            "custom_arbitrary_name",
            "my-toolchain",
            "nightly-2026-04-2",
        ];
        for case in valid_cases {
            let mut cfg = RustToolchainConfig {
                toolchain: case.to_owned(),
                ..Default::default()
            };
            cfg.finalize();
            assert_eq!(cfg.toolchain(), case.trim_start_matches('+'));
            assert!(Path::new(cfg.target_dir()).is_absolute());
            assert_eq!(
                cfg.talc_heap_size(),
                RustToolchainConfig::DEFAULT_TALC_HEAP_SIZE
            );
        }

        let mut padded = RustToolchainConfig {
            toolchain: "  +nightly-2026-04-02  ".to_owned(),
            ..Default::default()
        };
        padded.finalize();
        assert_eq!(padded.toolchain(), "nightly-2026-04-02");

        for invalid in ["++nightly-2026-04-02", "+", "   "] {
            let mut cfg = RustToolchainConfig {
                toolchain: invalid.to_owned(),
                ..Default::default()
            };
            cfg.finalize();
            assert_eq!(
                cfg.toolchain(),
                "stable",
                "非法 toolchain 应回退 stable: {invalid}"
            );
        }

        // 长度上限 64 字节：64 合法，65 回退 stable。
        let max_len = "a".repeat(64);
        assert!(RustToolchainConfig::is_valid_toolchain(&max_len));
        let mut cfg = RustToolchainConfig {
            toolchain: "a".repeat(65),
            ..Default::default()
        };
        cfg.finalize();
        assert_eq!(cfg.toolchain(), "stable");
    }

    #[test]
    fn test_valid_targets() {
        let valid_targets = [
            "x86_64-unknown-linux-gnu",
            "x86_64-pc-windows-msvc",
            "aarch64-apple-darwin",
            "aarch64-linux-android",
            "wasm32-unknown-unknown",
            "wasm32-wasip1",
            "riscv64gc-unknown-none-elf",
            "thumbv7em-none-eabihf",
            // 架构段内的 `.` 是合法字符（Cortex-M 的 main / base 子架构）。
            "thumbv8m.main-none-eabi",
            "thumbv8m.base-none-eabi",
        ];
        for t in valid_targets {
            let mut cfg = RustToolchainConfig {
                toolchain: "1.98.0".to_owned(),
                target: Some(t.to_owned()),
                ..Default::default()
            };
            cfg.finalize();
            assert_eq!(cfg.target(), Some(t));
        }

        // 整体 `.` / `..` 段与路径分隔符仍被拒绝。
        for invalid in [
            "x86_64-..-gnu",
            "x86_64-.-gnu",
            "..-linux-gnu",
            "x86_64-unknown-linux-gnu/../evil",
            "x86_64-unknown-linux-gnu\\evil",
            "thumbv8m.main-",
            "-thumbv8m.main-none",
        ] {
            assert!(
                !RustToolchainConfig::is_valid_target(invalid),
                "应当拒绝非法 target: {invalid}"
            );
        }
    }

    #[test]
    fn test_valid_target_dirs() {
        let valid_dirs = [
            ("/var/cache/albedollvm", "/var/cache/albedollvm"),
            ("/var/cache/albedollvm/", "/var/cache/albedollvm"),
            // Path 语义下空格、非 ASCII 与 `+` / `@` 都是合法文件名字符。
            ("/var/cache/albedollvm build", "/var/cache/albedollvm build"),
            (
                "/var/cache/albedollvm+cache@1",
                "/var/cache/albedollvm+cache@1",
            ),
            ("/var/cache/缓存目录", "/var/cache/缓存目录"),
        ];
        for (input, expected) in valid_dirs {
            let mut cfg = RustToolchainConfig {
                target_dir: input.to_owned(),
                ..Default::default()
            };
            cfg.finalize();
            if cfg!(windows) {
                assert!(
                    !RustToolchainConfig::is_valid_target_dir(input),
                    "Windows 宿主应拒绝无盘符的 POSIX 绝对路径: {input:?}"
                );
                assert_eq!(
                    cfg.target_dir(),
                    default_target_dir(),
                    "输入 {input:?} 应回退默认"
                );
            } else {
                assert_eq!(cfg.target_dir(), expected, "输入 {input:?} 校验失败");
            }
        }

        let windows_dirs = [
            (r"C:\cache\albedollvm", r"C:\cache\albedollvm"),
            (
                r"C:\Users\RUNNER~1\AppData\Local\Temp\albedollvm",
                r"C:\Users\RUNNER~1\AppData\Local\Temp\albedollvm",
            ),
            (r"C:\cache\albedollvm\", r"C:\cache\albedollvm"),
            ("C:/cache/albedollvm/", "C:/cache/albedollvm"),
            (r"\\server\share\albedollvm\", r"\\server\share\albedollvm"),
            (r"\\?\UNC\server\share\cache", r"\\?\UNC\server\share\cache"),
        ];
        for (input, expected) in windows_dirs {
            if cfg!(windows) {
                let mut cfg = RustToolchainConfig {
                    target_dir: input.to_owned(),
                    ..Default::default()
                };
                cfg.finalize();
                assert_eq!(cfg.target_dir(), expected, "输入 {input:?} 校验失败");
            } else {
                assert!(
                    !RustToolchainConfig::is_valid_target_dir(input),
                    "非 Windows 宿主应拒绝 Windows 绝对路径: {input:?}"
                );
                let mut cfg = RustToolchainConfig {
                    target_dir: input.to_owned(),
                    ..Default::default()
                };
                cfg.finalize();
                assert_eq!(cfg.target_dir(), default_target_dir());
            }
        }

        for relative in ["target", "build", "target/llvm-ir", ".cache/rs2ir_target"] {
            let mut cfg = RustToolchainConfig {
                target_dir: relative.to_owned(),
                ..Default::default()
            };
            cfg.finalize();
            assert_eq!(cfg.target_dir(), default_target_dir());
        }

        for dot_segment in [
            "/tmp/..",
            "/tmp/.",
            "/var/cache/../outside",
            "/../outside",
            "/tmp//sub",
            "/tmp/\0sub",
            r"C:\cache\..\outside",
            "C:/cache/./outside",
            r"\\server\share\..\outside",
        ] {
            let mut cfg = RustToolchainConfig {
                target_dir: dot_segment.to_owned(),
                ..Default::default()
            };
            cfg.finalize();
            assert!(
                !RustToolchainConfig::is_valid_target_dir(dot_segment),
                "应当拒绝含 . / .. 段的绝对路径: {dot_segment}"
            );
            assert_eq!(cfg.target_dir(), default_target_dir());
        }

        let fallback = PathBuf::from(default_target_dir());
        assert!(RustToolchainConfig::is_valid_target_dir(
            &default_target_dir()
        ));
        assert!(fallback.is_absolute());
        let temp_root = std::env::temp_dir().join("albedollvm");
        let fixed_fallback_root = if cfg!(windows) {
            PathBuf::from(r"C:\albedollvm")
        } else {
            PathBuf::from("/tmp/albedollvm")
        };
        assert!(
            fallback.starts_with(&temp_root) || fallback.starts_with(&fixed_fallback_root),
            "默认 target_dir 应位于临时目录或固定回退路径下: {}",
            fallback.display()
        );
        assert!(
            fallback
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    let mut parts = name.split('_');
                    parts.next() == Some("target")
                        && parts.next().is_some_and(|year| year.len() == 4)
                        && parts.next().is_some_and(|month| month.len() == 2)
                        && parts.next().is_some_and(|day| day.len() == 2)
                        && parts.next().is_none()
                })
        );
    }

    #[test]
    fn test_valid_and_fallback_talc_heap_sizes() {
        let valid_sizes = [
            RustToolchainConfig::MIN_TALC_HEAP_SIZE,
            64 * 1024,
            1024 * 1024,
            16 * 1024 * 1024,
            RustToolchainConfig::MAX_TALC_HEAP_SIZE,
        ];
        for size in valid_sizes {
            let mut cfg = RustToolchainConfig {
                talc_heap_size: size,
                ..Default::default()
            };
            cfg.finalize();
            assert_eq!(cfg.talc_heap_size(), size);
        }

        let invalid_sizes = [
            0,
            1,
            RustToolchainConfig::MIN_TALC_HEAP_SIZE - 1,
            RustToolchainConfig::MAX_TALC_HEAP_SIZE + 1,
            usize::MAX,
        ];
        for bad_size in invalid_sizes {
            assert!(!RustToolchainConfig::is_valid_talc_heap_size(bad_size));
            let mut cfg = RustToolchainConfig {
                talc_heap_size: bad_size,
                ..Default::default()
            };
            cfg.finalize();
            assert_eq!(
                cfg.talc_heap_size(),
                RustToolchainConfig::DEFAULT_TALC_HEAP_SIZE
            );
        }
    }

    #[test]
    fn test_strict_separation_between_toolchain_and_target() {
        for tc in [
            "1.98.0",
            "1.98",
            "stable",
            "beta",
            "nightly",
            "nightly-2026-04-02",
        ] {
            assert!(RustToolchainConfig::is_valid_toolchain(tc));
            assert!(
                !RustToolchainConfig::is_valid_target(tc),
                "toolchain '{tc}' 不应通过 target 校验"
            );
        }
        for target in [
            "x86_64-unknown-linux-gnu",
            "x86_64-pc-windows-msvc",
            "aarch64-apple-darwin",
            "wasm32-wasip1",
        ] {
            assert!(RustToolchainConfig::is_valid_target(target));
        }
        // 通道名 + target 的混合串可以当作自定义工具链名，但绝不能通过 target 校验。
        for mixed in [
            "stable-x86_64-unknown-linux-gnu",
            "1.98.0-x86_64-pc-windows-msvc",
            "nightly-2026-04-02-aarch64-apple-darwin",
        ] {
            assert!(
                !RustToolchainConfig::is_valid_target(mixed),
                "混合串 '{mixed}' 不应通过 target 校验"
            );
        }
    }

    #[test]
    fn test_reject_command_and_argument_injection() {
        let malicious_cases = [
            "1.98.0; rm -rf /",
            "stable && calc.exe",
            "x86_64-unknown-linux-gnu; id",
            "$(whoami)",
            "`id`",
            "--version",
            "--target=x86_64-unknown-linux-gnu",
            "-C",
            "../my-toolchain",
            // 空白 / 控制字符与选项前缀仍被拒绝。
            "toolchain with space",
            "toolchain\twith\ttab",
            "-leading-dash",
            "+leading-plus",
            "custom/arbitrary",
            // 路径段 `.` / `..` 以及首尾为 `.` 的名字不能当作工具链名。
            ".",
            "..",
            ".hidden",
            "stable.",
            ".nightly",
            "nightly.",
            ".a",
            "a.",
        ];
        for bad in malicious_cases {
            assert!(
                !RustToolchainConfig::is_valid_toolchain(bad),
                "应当拦截非法 toolchain 输入: {bad}"
            );
            assert!(
                !RustToolchainConfig::is_valid_target(bad),
                "应当拦截非法 target 输入: {bad}"
            );
            assert!(
                !RustToolchainConfig::is_valid_allocator(bad),
                "应当拦截非法 allocator 输入: {bad}"
            );
        }
        let malicious_dirs = [
            "target; rm -rf /",
            "target && calc.exe",
            "$(whoami)",
            "`id`",
            "--target-dir=/tmp",
            "-C",
            "/",
            ".",
            "..",
            "../outside",
            "target/../outside",
            "target/./sub",
            "target//sub",
            "target",
            "build",
            "target/llvm-ir",
            ".cache/rs2ir_target",
            r"C:relative\cache",
            r"\\server",
        ];
        for bad_dir in malicious_dirs {
            assert!(
                !RustToolchainConfig::is_valid_target_dir(bad_dir),
                "应当拦截非法 target_dir 输入: {bad_dir}"
            );
        }

        // 两种分隔符混用的 Windows 绝对路径：仅在 Windows 宿主上合法。
        for mixed in [r"\\server\share/mixed", "C:/cache\\mixed"] {
            assert_eq!(
                RustToolchainConfig::is_valid_target_dir(mixed),
                cfg!(windows),
                "混合分隔符路径 {mixed:?} 仅在 Windows 宿主上合法"
            );
        }
        for bad in [
            ".", "..", ".hidden", "stable.", ".nightly", "nightly.", ".a", "a.",
        ] {
            let mut cfg = RustToolchainConfig {
                toolchain: bad.to_owned(),
                ..Default::default()
            };
            cfg.finalize();
            assert_eq!(cfg.toolchain(), "stable", "{bad} 应回退为 stable");
            assert_eq!(cfg.plus_arg(), "+stable");
        }
        // 中间的 `.` 仍合法，不能把 `1.98.0` 一类版本名一起拒绝。
        assert!(RustToolchainConfig::is_valid_toolchain("1.98.0"));
        assert!(RustToolchainConfig::is_valid_toolchain("custom.toolchain"));
        let absolute = "/var/cache/albedollvm";
        assert_eq!(
            RustToolchainConfig::is_valid_target_dir(absolute),
            !cfg!(windows),
            "POSIX 绝对 target_dir 仅在非 Windows 宿主上合法: {absolute}"
        );
        for windows_absolute in [
            r"C:\cache\albedollvm",
            "C:/cache/albedollvm",
            r"\\server\share\albedollvm",
            r"\\?\UNC\server\share\cache",
        ] {
            if cfg!(windows) {
                assert!(
                    RustToolchainConfig::is_valid_target_dir(windows_absolute),
                    "应当接受 Windows 绝对 target_dir: {windows_absolute}"
                );
            } else {
                assert!(
                    !RustToolchainConfig::is_valid_target_dir(windows_absolute),
                    "非 Windows 宿主应拒绝 Windows 绝对 target_dir: {windows_absolute}"
                );
            }
        }
    }
}
