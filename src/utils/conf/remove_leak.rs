// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/remove_leak.rs

//! `[remove_leak]` 配置段：字符串常量擦除规则（内置与自定义规则合并、预筛收紧、
//! 规则级覆盖）；Pass 行为见 `src/passes/remove_leak.rs` 与 `docs/passes/remove_leak.md`。

use std::env;

use memchr::memmem::Finder;
use regex::bytes::{Match as BytesMatch, Regex as BytesRegex};
use serde::Deserialize;

use super::TAG;
use crate::pwarn;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RemoveLeakConfig {
    /// 是否启用该 Pass（关闭时输出跳过日志并返回）。
    pub enabled: bool,
    /// 是否启用内置规则（HomeDir / RustcLibrary / SrcPath / RustPanicAndBacktrace / TokioRuntimeFingerprint）。
    pub enable_builtins: bool,
    /// 默认启用内置规则时，finalize 后为内置规则与自定义规则的合并结果（别名 `rule`）。
    #[serde(alias = "rule")]
    pub rules: Vec<LeakRuleConfig>,

    #[serde(skip)]
    global_min_len: usize,
}

impl Default for RemoveLeakConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            enable_builtins: true,
            rules: Vec::new(),
            global_min_len: usize::MAX,
        }
    }
}

impl RemoveLeakConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            self.global_min_len = usize::MAX;
            return;
        }

        let mut custom_rules = std::mem::take(&mut self.rules);
        // 先校验自定义规则：无效规则不得先删除同名内置规则，否则会静默丢失内置擦除能力。
        custom_rules.retain_mut(|rule| rule.finalize_rule());

        if self.enable_builtins {
            let builtins = Self::builtin_rules();
            let mut merged = Vec::with_capacity(builtins.len() + custom_rules.len());
            let mut custom_slots: Vec<Option<LeakRuleConfig>> =
                custom_rules.into_iter().map(Some).collect();

            // 同名有效自定义规则在原内置槽位覆盖，保持内置规则槽位顺序不变。
            for mut builtin in builtins {
                if !builtin.finalize_rule() {
                    continue;
                }
                if let Some(slot) = custom_slots
                    .iter_mut()
                    .find(|c| c.as_ref().is_some_and(|c| c.name == builtin.name))
                {
                    merged.push(slot.take().expect("匹配到有效自定义规则"));
                } else {
                    merged.push(builtin);
                }
            }
            merged.extend(custom_slots.into_iter().flatten());
            self.rules = merged;
        } else {
            self.rules = custom_rules;
        }

        for (current_idx, rule) in self.rules.iter_mut().enumerate() {
            if rule.name.trim().is_empty() {
                rule.name = format!("unnamed_{current_idx}");
            }
        }

        self.global_min_len = self
            .rules
            .iter()
            .map(|r| r.prefilter_min_len)
            .min()
            .unwrap_or(usize::MAX);
    }

    /// 全局长度快筛：`min_len` 约束匹配跨度，整串只需不短于最短匹配下界。
    #[inline]
    pub fn might_match_any(&self, bytes: &[u8]) -> bool {
        bytes.len() >= self.global_min_len
    }

    /// 收集内置 `HomeDir` 规则使用的主目录候选：`HOME` / `USERPROFILE` /
    /// `HOMEDRIVE` + `HOMEPATH`，并为每个路径生成正反斜杠两种变体。
    ///
    /// Windows 产物常同时出现 `C:\Users\name` 与 `C:/Users/name`，只匹配原始写法会漏擦。
    fn home_dir_variants() -> Vec<String> {
        let mut raw: Vec<String> = Vec::new();
        for var in ["HOME", "USERPROFILE"] {
            if let Some(value) = env::var_os(var) {
                raw.push(value.to_string_lossy().into_owned());
            }
        }
        if let (Some(drive), Some(path)) = (env::var_os("HOMEDRIVE"), env::var_os("HOMEPATH")) {
            raw.push(format!(
                "{}{}",
                drive.to_string_lossy(),
                path.to_string_lossy()
            ));
        }

        let mut variants: Vec<String> = Vec::new();
        for home in raw {
            let trimmed = home.trim_end_matches(['/', '\\']);
            if trimmed.len() <= 1 {
                continue;
            }
            let mut push = |candidate: String| {
                if !variants.contains(&candidate) {
                    variants.push(candidate);
                }
            };
            push(trimmed.to_owned());
            if trimmed.contains('\\') {
                push(trimmed.replace('\\', "/"));
            }
            if trimmed.contains('/') {
                push(trimmed.replace('/', "\\"));
            }
        }
        variants
    }

    /// 内置默认规则集（按 HomeDir、RustcLibrary、SrcPath、RustPanicAndBacktrace、TokioRuntimeFingerprint 顺序）。
    pub fn builtin_rules() -> Vec<LeakRuleConfig> {
        const BUILTIN_LEAK_MAX_LEN: usize = 1024;

        let mut builtins = Vec::with_capacity(5);

        let home_dirs = Self::home_dir_variants();
        if home_dirs.is_empty() {
            pwarn!(TAG, "无法获取有效用户主目录，跳过内置 HomeDir 规则。");
        } else {
            // 多种主目录来源与斜杠变体合并为单个 alternation，最短变体决定匹配下界。
            let alternation = home_dirs
                .iter()
                .map(|home| regex::escape(home))
                .collect::<Vec<_>>()
                .join("|");
            let regex = format!("((?:{alternation})[a-zA-Z0-9_./\\@+~,=-]{{0,250}})");
            let min_len = home_dirs
                .iter()
                .map(String::len)
                .min()
                .unwrap_or(BUILTIN_LEAK_MAX_LEN);
            builtins.push(LeakRuleConfig::new(
                "HomeDir",
                min_len,
                Some(BUILTIN_LEAK_MAX_LEN),
                home_dirs,
                regex,
            ));
        }

        builtins.push(LeakRuleConfig::new(
            "RustcLibrary",
            56, // "/rustc/" (7) + hash (40) + "/library/" (9)
            Some(BUILTIN_LEAK_MAX_LEN),
            vec!["/rustc/".to_owned()],
            r"(/rustc/[0-9a-f]{40}/library/[a-zA-Z0-9_./\-]{0,200})",
        ));

        builtins.push(LeakRuleConfig::new(
            "SrcPath",
            7, // "src/.rs"
            Some(BUILTIN_LEAK_MAX_LEN),
            vec!["src/".to_owned(), r"src\".to_owned()],
            r"(src[/\\][a-zA-Z0-9_./\\@+~,=-]{0,200}\.rs)",
        ));

        builtins.push(LeakRuleConfig::new(
            "RustPanicAndBacktrace",
            6, // 最短匹配 ".llvm." (6) / "punycode{}" (10)
            None,
            vec![
                "panicked at".to_owned(),
                "RUST_BACKTRACE".to_owned(),
                "RUST_MIN_STACK".to_owned(),
                "stack backtrace".to_owned(),
                "_short_backtrace".to_owned(),
                "fatal runtime error:".to_owned(),
                "entered unreachable code".to_owned(),
                "assertion failed:".to_owned(),
                "::unwrap()` on a".to_owned(),
                "punycode{".to_owned(),
                ".llvm.".to_owned(),
            ],
            r"(panicked at|RUST_BACKTRACE(?:=1|=full)?|RUST_MIN_STACK|stack backtrace:|__rust_(?:begin|end)_short_backtrace|fatal runtime error:[a-zA-Z0-9_ ,:()'`.!\-]{0,120}|internal error: entered unreachable code[a-zA-Z0-9_ ,:()'`.!\-]{0,80}|assertion failed:[a-zA-Z0-9_ ,:()'`.!=<>+\-&|]{0,100}|called `(?:Option|Result)::unwrap\(\)` on an? `(?:None|Err)` value|punycode\{\}|\.llvm\.)",
        ));

        builtins.push(LeakRuleConfig::new(
            "TokioRuntimeFingerprint",
            6, // 为子串预筛生成的最短子串（6 字节）；正则最短匹配为 "Tokio "
            None,
            vec![
                "tokio-".to_owned(),
                "TOKIO_".to_owned(),
                "Tokio ".to_owned(),
            ],
            r"(tokio-rt-worker|TOKIO_[A-Z_]{6,40}|[a-zA-Z0-9 ,.`'()!:\-]{0,60}Tokio [a-zA-Z0-9 ,.`'()!:\-]{0,80})",
        ));

        builtins
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LeakRuleConfig {
    /// 规则名（与内置规则同名可覆盖内置规则）。
    pub name: String,
    /// 匹配跨度的最小字节长度；`0` 告警并修正为 `1`。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub min_len: usize,
    /// 匹配跨度的最大字节长度；不填则无上限。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_len: Option<usize>,
    /// 非空时需至少包含其中一个子串才进入正则匹配。
    pub substrings: Vec<String>,
    /// 原始字节正则；为空或编译失败时规则告警并被跳过。
    pub regex: String,

    #[serde(skip)]
    compiled_substrings: Vec<Finder<'static>>,
    #[serde(skip)]
    compiled_regex: Option<BytesRegex>,
    /// 子串预筛下界：`max(用户 min_len, 最短预筛子串长度)`。
    ///
    /// 只用于整串长度快筛，绝不作为匹配跨度下界：正则可以在子串之外的
    /// 位置匹配到比最短子串更短的文本，用前筛下界过滤匹配会静默丢擦除。
    #[serde(skip)]
    prefilter_min_len: usize,
}

impl Default for LeakRuleConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            min_len: 1,
            max_len: None,
            substrings: Vec::new(),
            regex: String::new(),
            compiled_substrings: Vec::new(),
            compiled_regex: None,
            prefilter_min_len: 1,
        }
    }
}

impl LeakRuleConfig {
    /// 构造一条自定义规则（尚未调用 `finalize_rule()` 校验与编译）。
    pub fn new(
        name: impl Into<String>,
        min_len: usize,
        max_len: Option<usize>,
        substrings: Vec<String>,
        regex: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            min_len,
            max_len,
            substrings,
            regex: regex.into(),
            compiled_substrings: Vec::new(),
            compiled_regex: None,
            prefilter_min_len: 1,
        }
    }

    fn finalize_rule(&mut self) -> bool {
        if self.min_len == 0 {
            pwarn!(
                TAG,
                "[[remove_leak.rules]] 规则 '{}' 的 min_len = 0 无效，已修正为 1。",
                self.name
            );
            self.min_len = 1;
        }
        if let Some(max_len) = self.max_len
            && max_len < self.min_len
        {
            pwarn!(
                TAG,
                "[[remove_leak.rules]] 规则 '{}' 的 max_len ({}) < min_len ({})，已跳过。",
                self.name,
                max_len,
                self.min_len
            );
            return false;
        }

        self.compiled_substrings.clear();
        for s in &self.substrings {
            if !s.is_empty() {
                self.compiled_substrings
                    .push(Finder::new(s.as_bytes()).into_owned());
            }
        }

        // 用最短子串收紧预筛下界（而非用户匹配下界 min_len）。
        self.prefilter_min_len = self.min_len;
        if let Some(shortest_sub) = self
            .compiled_substrings
            .iter()
            .map(|f| f.needle().len())
            .min()
        {
            if let Some(max_len) = self.max_len
                && shortest_sub > max_len
            {
                pwarn!(
                    TAG,
                    "[[remove_leak.rules]] 规则 '{}' 的预筛子串最短长度 ({}) 超过 max_len ({})，永远无法命中，已跳过。",
                    self.name,
                    shortest_sub,
                    max_len
                );
                return false;
            }
            self.prefilter_min_len = self.prefilter_min_len.max(shortest_sub);
        }

        if self.regex.is_empty() {
            pwarn!(
                TAG,
                "[[remove_leak.rules]] 规则 '{}' 的 regex 为空，已跳过。",
                self.name
            );
            return false;
        }

        match BytesRegex::new(&self.regex) {
            Ok(re) => {
                self.compiled_regex = Some(re);
                true
            }
            Err(err) => {
                let reason = super::regex_error_reason(&err);
                pwarn!(
                    TAG,
                    "[[remove_leak.rules]] 规则 '{}' 正则编译失败，已跳过 (模式长度 {} 字节, 原因: {})",
                    self.name,
                    self.regex.len(),
                    reason
                );
                false
            }
        }
    }

    /// 长度预筛下界 + 子串预筛；`max_len` 与用户 `min_len` 只约束匹配跨度，
    /// 需在找到匹配后由 [`Self::match_len_in_range`] 判定。
    #[inline]
    pub fn might_match(&self, bytes: &[u8]) -> bool {
        if bytes.len() < self.prefilter_min_len {
            return false;
        }
        if self.compiled_substrings.is_empty() {
            return true;
        }
        self.compiled_substrings
            .iter()
            .any(|finder| finder.find(bytes).is_some())
    }

    /// 匹配跨度是否落在 `[min_len, max_len]` 区间内。
    #[inline]
    pub fn match_len_in_range(&self, match_len: usize) -> bool {
        match_len >= self.min_len && self.max_len.is_none_or(|max| match_len <= max)
    }

    /// 从 `start` 偏移处搜索下一个正则匹配。
    #[inline]
    pub fn find_at<'a>(&self, bytes: &'a [u8], start: usize) -> Option<BytesMatch<'a>> {
        self.compiled_regex.as_ref()?.find_at(bytes, start)
    }

    /// 在 `[start, start + max_len)` 窗口内寻找从 `start` 起始的更短匹配，
    /// 返回绝对 `(start, end)`；窗口内首个匹配不从起点开始时视为无匹配。
    ///
    /// 用于贪婪尾部让同一起点匹配超出 `max_len` 时回收可接受的前缀匹配。
    #[inline]
    pub fn find_prefix_within(
        &self,
        bytes: &[u8],
        start: usize,
        max_len: usize,
    ) -> Option<(usize, usize)> {
        let re = self.compiled_regex.as_ref()?;
        let end = start.checked_add(max_len)?.min(bytes.len());
        if end <= start {
            return None;
        }
        let found = re.find(&bytes[start..end])?;
        (found.start() == 0).then_some((start, start + found.end()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_finalize_and_matching() {
        let toml_str = r#"
            enabled = true
            enable_builtins = true

            [[rules]]
            name = "CustomBuildHost"
            substrings = ["builder@corp.internal"]
            regex = 'builder@corp\.internal:[a-zA-Z0-9_/\-]+'
        "#;

        let mut cfg: RemoveLeakConfig = toml::from_str(toml_str).unwrap();
        cfg.finalize();

        let custom_rule = cfg
            .rules
            .iter()
            .find(|r| r.name == "CustomBuildHost")
            .unwrap();
        assert_eq!(custom_rule.min_len, 1, "子串预筛不得抬高用户 min_len");
        assert_eq!(custom_rule.prefilter_min_len, "builder@corp.internal".len());

        let sample = b"Error at src/utils/conf.rs:42 built by builder@corp.internal:/work/repo";
        assert!(cfg.might_match_any(sample));
        assert!(custom_rule.might_match(sample));
        let m = custom_rule.find_at(sample, 0).unwrap();
        assert_eq!(
            &sample[m.start()..m.end()],
            b"builder@corp.internal:/work/repo"
        );
    }

    #[test]
    fn test_zero_min_len_is_fixed_to_one() {
        let toml_str = r#"
            enabled = true
            enable_builtins = false

            [[rules]]
            name = "ZeroMin"
            min_len = 0
            regex = 'secret'
        "#;

        let mut cfg: RemoveLeakConfig = toml::from_str(toml_str).unwrap();
        cfg.finalize();
        assert_eq!(cfg.rules.len(), 1);
        assert_eq!(cfg.rules[0].min_len, 1);
    }

    #[test]
    fn test_invalid_custom_rule_keeps_builtin() {
        let toml_str = r#"
            enabled = true
            enable_builtins = true

            [[rules]]
            name = "SrcPath"
            regex = ""
        "#;

        let mut cfg: RemoveLeakConfig = toml::from_str(toml_str).unwrap();
        cfg.finalize();

        let src_path = cfg
            .rules
            .iter()
            .find(|r| r.name == "SrcPath")
            .expect("内置 SrcPath 规则必须保留");
        assert!(src_path.compiled_regex.is_some());
        assert_eq!(
            cfg.rules.iter().filter(|r| r.name == "SrcPath").count(),
            1,
            "无效自定义规则不应残留或重复"
        );
    }
}
