// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/rust_toolchain.rs

use super::TAG;
use crate::pwarn;
use regex::Regex;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// 合法工具链名：`(stable|beta|nightly)[-YYYY-MM-DD]` 或 `1.98[.0]`。
static TOOLCHAIN_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:stable|beta|nightly)(?:-\d{4}-\d{2}-\d{2})?|\d+\.\d+(?:\.\d+)?)$")
        .expect("内置 TOOLCHAIN_REGEX 正则编译失败")
});

/// 合法 Target Triple（2~4 段，如 `x86_64-unknown-linux-gnu`）。
static TARGET_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-zA-Z][a-zA-Z0-9_]*-[a-zA-Z][a-zA-Z0-9_]*(?:-[a-zA-Z][a-zA-Z0-9_.]*){0,2}$")
        .expect("内置 TARGET_REGEX 正则编译失败")
});

/// POSIX / Windows 绝对路径中的单个路径段。
static TARGET_DIR_SEGMENT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    // `~` 用于 Windows 8.3 短路径（如 `RUNNER~1`），作为参数传递不会触发 shell 展开。
    Regex::new(r"^[a-zA-Z0-9_.~][a-zA-Z0-9_.\-~]*$")
        .expect("内置 TARGET_DIR_SEGMENT_REGEX 正则编译失败")
});

/// `[rust_toolchain]` 顶层配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RustToolchainConfig {
    /// 用于 `rs2ir` 动态生成 LLVM IR 的 Rust 工具链版本（LLVM 主版本必须与
    /// 当前启用的 `llvm*` 特性 / `llvm_pass::LLVM_VERSION_MAJOR` 一致）
    pub toolchain: String,
    /// 可选：目标平台三元组（`--target`）
    pub target: Option<String>,
    /// 必须是当前宿主平台支持的绝对路径（非 Windows 仅 POSIX；Windows 额外支持盘符 / UNC）；
    /// 路径段仅允许 ASCII 字母数字与 `_.-~`（`-` 不可作首字符），禁止 `.` / `..`；
    /// 非法时回退默认临时目录（`/tmp/albedollvm/...` 或 `C:\albedollvm\...`），
    /// 默认是临时目录下的 `albedollvm/target_YYYY_MM_DD`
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
        let trimmed_tc = self.toolchain.trim().trim_start_matches('+');
        if trimmed_tc.is_empty() {
            self.toolchain = "stable".to_owned();
        } else if !Self::is_valid_toolchain(trimmed_tc) {
            let fallback = "stable".to_owned();
            pwarn!(
                TAG,
                "[rust_toolchain] toolchain（长度 {} 字节）未通过版本正则校验（请勿混入 target 后缀），已回退为 '{}'。",
                self.toolchain.len(),
                fallback
            );
            self.toolchain = fallback;
        } else if trimmed_tc.len() != self.toolchain.len() {
            self.toolchain = trimmed_tc.to_owned();
        }

        if let Some(raw_target) = &self.target {
            let trimmed_target = raw_target.trim();
            if trimmed_target.is_empty() {
                self.target = None;
            } else if !Self::is_valid_target(trimmed_target) {
                let fallback = None;
                pwarn!(
                    TAG,
                    "[rust_toolchain] target（长度 {} 字节）未通过目标三元组正则校验，已回退为 {:?}。",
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
                    "[rust_toolchain] target_dir（长度 {} 字节）未通过构建目录安全校验（须为当前宿主平台支持的绝对路径，路径段仅允许 ASCII 字母数字与 `_.-~` 且不得为 `.` / `..`），已回退为默认临时目录。",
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

    /// 校验是否为纯工具链版本/通道名
    #[inline]
    pub fn is_valid_toolchain(s: &str) -> bool {
        TOOLCHAIN_REGEX.is_match(s)
    }

    /// 校验是否为合法的 Target Triple（严格排除通道名前缀）
    #[inline]
    pub fn is_valid_target(s: &str) -> bool {
        !s.starts_with("stable-")
            && !s.starts_with("beta-")
            && !s.starts_with("nightly-")
            && TARGET_REGEX.is_match(s)
    }

    /// 校验是否为当前宿主平台支持的绝对路径（非 Windows 仅 POSIX；Windows 额外支持盘符 / UNC），
    /// 路径段仅允许 ASCII 字母数字与 `_.-~`（`-` 不可作首字符）且禁止 `.` / `..`。
    #[inline]
    pub fn is_valid_target_dir(s: &str) -> bool {
        let Some(segments) = absolute_target_dir_segments(s) else {
            return false;
        };
        !segments.is_empty()
            && segments.iter().all(|segment| {
                *segment != "." && *segment != ".." && TARGET_DIR_SEGMENT_REGEX.is_match(segment)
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
    // temp_dir 含空格 / 非 ASCII 等非法段时退回到固定 ASCII 路径。
    if cfg!(windows) {
        format!(r"C:\albedollvm\{date_dir}")
    } else {
        format!("/tmp/albedollvm/{date_dir}")
    }
}

/// 去除绝对路径末尾的一个平台分隔符；根路径本身保持不变。
fn normalize_absolute_target_dir(path: &str) -> Option<String> {
    absolute_target_dir_segments(path)?;
    let separator = if path.contains('\\') && !path.contains('/') {
        '\\'
    } else {
        '/'
    };
    let root = if separator == '\\' {
        if let Some(rest) = path.strip_prefix(r"\\") {
            rest.find('\\').map(|share_end| &path[..=share_end + 2])
        } else {
            path.get(..3)
        }
    } else {
        Some("/")
    };
    let normalized = path.strip_suffix(separator).unwrap_or(path);
    if root.is_some_and(|root| normalized.len() < root.len()) {
        Some(path.to_owned())
    } else {
        Some(normalized.to_owned())
    }
}

/// 返回绝对路径的普通路径段；无法识别为受支持的绝对路径时返回 `None`。
fn absolute_target_dir_segments(path: &str) -> Option<Vec<&str>> {
    if path.starts_with('/') && !path.contains('\\') {
        return Some(path.split('/').skip(1).collect());
    }

    // Windows 盘符 / UNC 在非 Windows 宿主上会被当作相对路径，必须拒绝。
    if !cfg!(windows) {
        return None;
    }

    let bytes = path.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
    {
        let separator = bytes[2] as char;
        if path
            .chars()
            .any(|ch| matches!(ch, '\\' | '/') && ch != separator)
        {
            return None;
        }
        return Some(path[3..].split(separator).collect());
    }

    let unc_prefix = path
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| path.strip_prefix(r"\\"))
        .map(|rest| (rest, '\\'))?;
    let (rest, separator) = unc_prefix;
    if rest
        .chars()
        .any(|ch| matches!(ch, '\\' | '/') && ch != separator)
    {
        return None;
    }
    let mut segments = rest.split(separator);
    let server = segments.next()?;
    let share = segments.next()?;
    if server.is_empty() || share.is_empty() {
        return None;
    }
    Some(segments.collect())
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
    }

    #[test]
    fn test_valid_target_dirs() {
        let valid_dirs = [
            ("/var/cache/albedollvm", "/var/cache/albedollvm"),
            ("/var/cache/albedollvm/", "/var/cache/albedollvm"),
        ];
        for (input, expected) in valid_dirs {
            let mut cfg = RustToolchainConfig {
                target_dir: input.to_owned(),
                ..Default::default()
            };
            cfg.finalize();
            assert_eq!(cfg.target_dir(), expected, "输入 {input:?} 校验失败");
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
            assert!(
                !RustToolchainConfig::is_valid_toolchain(target),
                "target '{target}' 不应通过 toolchain 校验"
            );
        }
        for mixed in [
            "stable-x86_64-unknown-linux-gnu",
            "1.98.0-x86_64-pc-windows-msvc",
            "nightly-2026-04-02-aarch64-apple-darwin",
        ] {
            assert!(
                !RustToolchainConfig::is_valid_toolchain(mixed),
                "混合串 '{mixed}' 不应通过 toolchain 校验"
            );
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
            "nightly-2026-04-2", // 日期格式错误
            "custom_arbitrary_name",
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
            r"\\server\\cache",
            "C:/cache\\mixed",
        ];
        for bad_dir in malicious_dirs {
            assert!(
                !RustToolchainConfig::is_valid_target_dir(bad_dir),
                "应当拦截非法 target_dir 输入: {bad_dir}"
            );
        }
        let absolute = "/var/cache/albedollvm";
        assert!(
            RustToolchainConfig::is_valid_target_dir(absolute),
            "应当接受绝对 target_dir: {absolute}"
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
