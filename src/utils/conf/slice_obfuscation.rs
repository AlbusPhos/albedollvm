// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/slice_obfuscation.rs

//! `[slice_obfuscation]` 配置段：常量数组规则匹配、宽度与等级校验、栈预算与
//! 抽样概率归一；Pass 行为见 `src/passes/slice_obfuscation.rs` 与
//! `docs/passes/slice_obfuscation.md`。

use super::TAG;
use crate::{pdebug, pwarn};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use lib_unknown::rand::core::random_range;
use memchr::memmem::Finder;
use regex::bytes::Regex as BytesRegex;
use serde::de::{self, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::fmt;

const MIN_OBF_LEVEL: u8 = 0;
const MAX_OBF_LEVEL: u8 = 3;
pub const DEFAULT_BIT_WIDTH: u8 = 8;
/// 默认单函数栈解密空间预算：4 KiB。
pub const DEFAULT_STACK_BUDGET: usize = 4096;
/// 栈解密空间安全上限：64 KiB，防止栈溢出。
pub const MAX_STACK_BUDGET: usize = 64 * 1024;

const fn default_level() -> u8 {
    1
}

/// 可按机器端序零拷贝重解释为字节串的基元类型。
pub trait ObfDataElement: Copy + Sized + 'static {
    /// 元素位宽（8 / 16 / 32 / 64 / 128）
    const BIT_WIDTH: u8;

    /// 按当前机器端序（Native Endian）将元素切片零拷贝转为字节切片
    #[inline]
    fn as_ne_bytes(slice: &[Self]) -> &[u8] {
        // SAFETY: Self 为无填充字节的定宽整数原语，任意位模式有效，且 u8 对齐要求为 1
        unsafe { core::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), size_of_val(slice)) }
    }
}

impl ObfDataElement for u8 {
    const BIT_WIDTH: u8 = 8;
}
impl ObfDataElement for u16 {
    const BIT_WIDTH: u8 = 16;
}
impl ObfDataElement for u32 {
    const BIT_WIDTH: u8 = 32;
}
impl ObfDataElement for u64 {
    const BIT_WIDTH: u8 = 64;
}
impl ObfDataElement for u128 {
    const BIT_WIDTH: u8 = 128;
}

/// `[slice_obfuscation]` 顶层配置
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SliceObfuscationConfig {
    /// 是否启用该 Pass（关闭时输出跳过日志并返回）。
    pub enabled: bool,
    /// 单函数栈解密最大字节预算（0 表示全部使用 Lazy 静态堆模式）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub stack_budget: usize,
    /// 未命中规则的 8-bit 字节串抽样概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_pct: u8,
    /// 未命中规则时 16/32/64/128-bit 元素的抽样概率 (0..=100)；默认 0 仅对 8-bit
    /// 字节串抽样（跳过宽元素抽样）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_pct_wide: u8,
    /// 单个常量参与混淆的最大字节数（0 表示不限制）；规则可用 `max_bytes` 覆盖。
    /// 默认值较小以避免对超大只读数据段做无意义的解密展开。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub max_bytes: usize,
    /// `other_pct` / `other_pct_wide` 抽样命中时使用的混淆等级（0..=3，越界截断；
    /// `0` = `obfstr`，`1..=3` = `obfstr2`）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_level: u8,
    /// 规则列表（别名 `rule`）。
    #[serde(alias = "rule")]
    pub rules: Vec<SliceRuleConfig>,
}

impl Default for SliceObfuscationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            stack_budget: DEFAULT_STACK_BUDGET,
            other_pct: 20,
            other_pct_wide: 0,
            max_bytes: 4096,
            other_level: default_level(),
            rules: Vec::new(),
        }
    }
}

/// `[[slice_obfuscation.rules]]`。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SliceRuleConfig {
    /// 规则名；留空时在 `finalize()` 中生成 `unnamed_N`。
    pub name: String,
    /// 元素位宽，仅支持 `8` / `16` / `32` / `64` / `128`。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub width: u8,
    /// 精确字节长度；与 `min_len` / `max_len` 互斥。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub len: Option<usize>,
    /// 匹配的最小字节长度；`0` 告警并归一为 `1`。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub min_len: Option<usize>,
    /// 匹配的最大字节长度；未设置则无上限。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_len: Option<usize>,
    /// 匹配的 LLVM 模块名子串。
    pub module: Option<String>,
    /// 子序列预筛（三选一）：字符串列表，按 `width` 编码为机器端序字节。
    pub substr: Vec<String>,
    /// Base64 编码的原始字节子序列列表。
    pub subb64: Vec<String>,
    /// 元素数组形式（整数或 `"0x..."`），按 `width` 展开。
    #[serde(deserialize_with = "deserialize_u128_vec")]
    pub subarr: Vec<u128>,
    /// 按原始字节匹配的正则；为空或编译失败时规则被跳过。
    pub regex: Option<String>,
    /// 要求以元素级 NUL 结尾。
    pub with_nul: bool,
    /// 排除规则；命中后跳过该常量。
    pub exclude: bool,
    /// 混淆等级：`0` = `obfstr`，`1..=3` = `obfstr2`，越界截断。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub level: u8,
    /// 覆盖全局 `max_bytes`；`0` 表示该规则不限制长度。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_bytes: Option<usize>,

    #[serde(skip)]
    effective_min_len: usize,
    #[serde(skip)]
    effective_max_len: Option<usize>,
    #[serde(skip)]
    compiled_subbytes: Vec<Finder<'static>>,
    #[serde(skip)]
    compiled_regex: Option<BytesRegex>,
}

impl Default for SliceRuleConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            width: DEFAULT_BIT_WIDTH,
            len: None,
            min_len: None,
            max_len: None,
            module: None,
            substr: Vec::new(),
            subb64: Vec::new(),
            subarr: Vec::new(),
            regex: None,
            with_nul: false,
            exclude: false,
            level: default_level(),
            max_bytes: None,
            effective_min_len: 0,
            effective_max_len: None,
            compiled_subbytes: Vec::new(),
            compiled_regex: None,
        }
    }
}

impl SliceObfuscationConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }
        if self.stack_budget > MAX_STACK_BUDGET {
            pwarn!(
                TAG,
                "[slice_obfuscation] stack_budget = {} 超出安全上限 {} (64 KiB)，已截断为 {}。",
                self.stack_budget,
                MAX_STACK_BUDGET,
                MAX_STACK_BUDGET
            );
            self.stack_budget = MAX_STACK_BUDGET;
        }
        for field in ["other_pct", "other_pct_wide"] {
            let value = if field == "other_pct" {
                self.other_pct
            } else {
                self.other_pct_wide
            };
            if value > 100 {
                pwarn!(
                    TAG,
                    "[slice_obfuscation] {} = {} 超出 0..=100 范围，已截断为 100。",
                    field,
                    value
                );
                if field == "other_pct" {
                    self.other_pct = 100;
                } else {
                    self.other_pct_wide = 100;
                }
            }
        }
        self.other_level = clamp_level("[slice_obfuscation] other_level", self.other_level);

        let mut idx = 0usize;
        self.rules.retain_mut(|rule| {
            let current_idx = idx;
            idx += 1;
            if rule.name.trim().is_empty() {
                rule.name = format!("unnamed_{current_idx}");
            }
            rule.finalize_rule()
        });
    }

    /// 泛型决策入口；按机器端序零拷贝转字节匹配。
    #[inline]
    pub fn decide<T: ObfDataElement>(&self, data: &[T], module: Option<&str>) -> Option<u8> {
        if data.is_empty() {
            return None;
        }
        self.decide_raw(T::as_ne_bytes(data), T::BIT_WIDTH, module)
    }

    /// 返回 `Some(level)` 表示应混淆，`None` 表示跳过。
    pub fn decide_raw(&self, raw_bytes: &[u8], bit_width: u8, module: Option<&str>) -> Option<u8> {
        if !self.enabled || raw_bytes.is_empty() || !matches!(bit_width, 8 | 16 | 32 | 64 | 128) {
            return None;
        }
        let elem_bytes = usize::from(bit_width / 8);
        if !raw_bytes.len().is_multiple_of(elem_bytes) {
            return None;
        }

        let mut matched_include: Option<(usize, &SliceRuleConfig)> = None;
        for (idx, rule) in self.rules.iter().enumerate() {
            if rule.exclude {
                if rule.matches_raw(raw_bytes, bit_width, module) {
                    pdebug!(
                        TAG,
                        "[slice_obfuscation] 常量数组 (width={}, bytes={}, module={:?}) 命中排除规则 #{} ({})，跳过。",
                        bit_width,
                        raw_bytes.len(),
                        module,
                        idx,
                        rule.name
                    );
                    return None;
                }
            } else if matched_include.is_none() && rule.matches_raw(raw_bytes, bit_width, module) {
                matched_include = Some((idx, rule));
            }
        }

        if let Some((idx, rule)) = matched_include {
            let limit = rule.max_bytes.unwrap_or(self.max_bytes);
            if limit != 0 && raw_bytes.len() > limit {
                pdebug!(
                    TAG,
                    "[slice_obfuscation] 常量数组 (width={}, bytes={}) 命中规则 #{} ({})，但超过 max_bytes = {}，跳过。",
                    bit_width,
                    raw_bytes.len(),
                    idx,
                    rule.name,
                    limit
                );
                return None;
            }
            pdebug!(
                TAG,
                "[slice_obfuscation] 常量数组 (width={}, bytes={}, module={:?}) 命中启用规则 #{} ({})，level = {}。",
                bit_width,
                raw_bytes.len(),
                module,
                idx,
                rule.name,
                rule.level
            );
            return Some(rule.level);
        }

        // 未命中显式规则时按元素位宽选择抽样概率（8-bit 用 other_pct，
        // 其余宽度用 other_pct_wide，默认 0 表示仅对 8-bit 字节串抽样）。
        let sampling_pct = if bit_width == DEFAULT_BIT_WIDTH {
            self.other_pct
        } else {
            self.other_pct_wide
        };
        if sampling_pct == 0 {
            return None;
        }
        if self.max_bytes != 0 && raw_bytes.len() > self.max_bytes {
            return None;
        }
        if random_range(1..=100u8) <= sampling_pct {
            pdebug!(
                TAG,
                "[slice_obfuscation] 常量数组 (width={}, bytes={}, module={:?}) 命中 other_pct 概率抽样 ({}%)，level = {}。",
                bit_width,
                raw_bytes.len(),
                module,
                sampling_pct,
                self.other_level
            );
            Some(self.other_level)
        } else {
            None
        }
    }
}

impl SliceRuleConfig {
    fn finalize_rule(&mut self) -> bool {
        if !matches!(self.width, 8 | 16 | 32 | 64 | 128) {
            pwarn!(
                TAG,
                "[[slice_obfuscation.rules]] 规则 '{}' 的 width = {} 不合法（仅支持 8, 16, 32, 64, 128），已忽略。",
                self.name,
                self.width
            );
            return false;
        }

        if self.len.is_some() && (self.min_len.is_some() || self.max_len.is_some()) {
            pwarn!(
                TAG,
                "[[slice_obfuscation.rules]] 规则 '{}' 的 len 与 min_len / max_len 互斥，不可同时配置，已忽略。",
                self.name
            );
            return false;
        }

        if let Some(exact_len) = self.len {
            if exact_len == 0 {
                pwarn!(
                    TAG,
                    "[[slice_obfuscation.rules]] 规则 '{}' 的 len 不能为 0，已忽略。",
                    self.name
                );
                return false;
            }
            self.effective_min_len = exact_len;
            self.effective_max_len = Some(exact_len);
        } else {
            if self.min_len == Some(0) {
                pwarn!(
                    TAG,
                    "[[slice_obfuscation.rules]] 规则 '{}' 的 min_len = 0 无效，已按 1 处理。",
                    self.name
                );
                self.min_len = Some(1);
            }
            let eff_min = self.min_len.unwrap_or(1).max(1);
            if let Some(max_len) = self.max_len
                && max_len < eff_min
            {
                pwarn!(
                    TAG,
                    "[[slice_obfuscation.rules]] 规则 '{}' 的 max_len ({}) < min_len ({})，已忽略。",
                    self.name,
                    max_len,
                    eff_min
                );
                return false;
            }
            self.effective_min_len = eff_min;
            self.effective_max_len = self.max_len;
        }

        self.level = clamp_level(&format!("规则 '{}' level", self.name), self.level);

        if let Some(m) = &self.module {
            let trimmed = m.trim();
            if trimmed.is_empty() {
                pwarn!(
                    TAG,
                    "[[slice_obfuscation.rules]] 规则 '{}' 的 module 不能为空字符串，已忽略。",
                    self.name
                );
                return false;
            }
            self.module = Some(trimmed.to_owned());
        }

        // substr / subb64 / subarr 至多启用其一。
        let has_substr = !self.substr.is_empty();
        let has_b64 = !self.subb64.is_empty();
        let has_arr = !self.subarr.is_empty();
        let active_sub_count = u8::from(has_substr) + u8::from(has_b64) + u8::from(has_arr);
        if active_sub_count > 1 {
            pwarn!(
                TAG,
                "[[slice_obfuscation.rules]] 规则 '{}' 只能选择 substr / subb64 / subarr 之一（当前启用数: {}），已忽略。",
                self.name,
                active_sub_count
            );
            return false;
        }

        self.compiled_subbytes.clear();
        if active_sub_count == 1 {
            if has_substr {
                for s in &self.substr {
                    if !s.is_empty() {
                        let encoded = encode_substr_ne_bytes(s, self.width);
                        self.compiled_subbytes
                            .push(Finder::new(&encoded).into_owned());
                    }
                }
            } else if has_b64 {
                for (sub_idx, b64) in self.subb64.iter().enumerate() {
                    let trimmed = b64.trim();
                    let decoded = STANDARD
                        .decode(trimmed)
                        .or_else(|_| STANDARD_NO_PAD.decode(trimmed));
                    match decoded {
                        Ok(bytes) if !bytes.is_empty() => {
                            self.compiled_subbytes
                                .push(Finder::new(&bytes).into_owned());
                        }
                        Ok(_) => {
                            pwarn!(
                                TAG,
                                "[[slice_obfuscation.rules]] 规则 '{}' 含有解码后为空的 subb64 项，已忽略该规则。",
                                self.name
                            );
                            return false;
                        }
                        Err(_) => {
                            pwarn!(
                                TAG,
                                "[[slice_obfuscation.rules]] 规则 '{}' 的第 {} 个 subb64 项（长度 {} 字节）解码失败，已忽略该规则。",
                                self.name,
                                sub_idx,
                                b64.len()
                            );
                            return false;
                        }
                    }
                }
            } else if has_arr {
                match encode_subarr_ne_bytes(&self.subarr, self.width) {
                    Ok(bytes) => {
                        self.compiled_subbytes
                            .push(Finder::new(&bytes).into_owned());
                    }
                    Err(bad_idx) => {
                        pwarn!(
                            TAG,
                            "[[slice_obfuscation.rules]] 规则 '{}' 的 subarr 第 {} 个元素超出 {}-bit 无符号整数范围，已忽略。",
                            self.name,
                            bad_idx,
                            self.width
                        );
                        return false;
                    }
                }
            }

            if self.compiled_subbytes.is_empty() {
                pwarn!(
                    TAG,
                    "[[slice_obfuscation.rules]] 规则 '{}' 的有效预筛子序列为空，已忽略。",
                    self.name
                );
                return false;
            }

            if self.with_nul {
                const ZERO_NUL: [u8; 16] = [0u8; 16];
                let nul_bytes = usize::from(self.width / 8);
                if self
                    .compiled_subbytes
                    .iter()
                    .any(|f| f.needle().ends_with(&ZERO_NUL[..nul_bytes]))
                {
                    pwarn!(
                        TAG,
                        "[[slice_obfuscation.rules]] 规则 '{}' 已开启 with_nul = true，预筛子序列不应以 {} 字节的 0 结尾，已忽略。",
                        self.name,
                        nul_bytes
                    );
                    return false;
                }
            }

            if let Some(shortest_sub) = self
                .compiled_subbytes
                .iter()
                .map(|f| f.needle().len())
                .min()
            {
                if let Some(max_len) = self.effective_max_len
                    && shortest_sub > max_len
                {
                    pwarn!(
                        TAG,
                        "[[slice_obfuscation.rules]] 规则 '{}' 的预筛子序列最短字节数 ({}) 超过长度上限 ({})，永远无法命中，已忽略。",
                        self.name,
                        shortest_sub,
                        max_len
                    );
                    return false;
                }
                self.effective_min_len = self.effective_min_len.max(shortest_sub);
            }
        }

        self.compiled_regex = None;
        if let Some(pattern) = &self.regex {
            if pattern.is_empty() {
                pwarn!(
                    TAG,
                    "[[slice_obfuscation.rules]] 规则 '{}' 的 regex 不能为空字符串，已忽略。",
                    self.name
                );
                return false;
            }
            match BytesRegex::new(pattern) {
                Ok(re) => self.compiled_regex = Some(re),
                Err(err) => {
                    let reason = super::regex_error_reason(&err);
                    pwarn!(
                        TAG,
                        "[[slice_obfuscation.rules]] 规则 '{}' 的正则编译失败（模式长度 {} 字节，原因: {}），已忽略。",
                        self.name,
                        pattern.len(),
                        reason
                    );
                    return false;
                }
            }
        }

        let has_any_matcher = !self.compiled_subbytes.is_empty()
            || self.compiled_regex.is_some()
            || self.module.is_some();
        if !has_any_matcher {
            pwarn!(
                TAG,
                "[[slice_obfuscation.rules]] 规则 '{}' 必须在 子序列(substr/subb64/subarr)、正则(regex)、模块(module) 三者中至少配置一个，已忽略。",
                self.name
            );
            return false;
        }

        true
    }

    #[inline]
    pub fn matches<T: ObfDataElement>(&self, data: &[T], module: Option<&str>) -> bool {
        self.matches_raw(T::as_ne_bytes(data), T::BIT_WIDTH, module)
    }

    /// 位宽 → 模块 → NUL 剥离 → 长度 → 子序列 → 正则逐级过滤。
    #[inline]
    pub fn matches_raw(&self, raw_bytes: &[u8], bit_width: u8, module: Option<&str>) -> bool {
        if bit_width != self.width {
            return false;
        }

        if let Some(target_mod) = &self.module {
            let Some(current_mod) = module else {
                return false;
            };
            if !current_mod.contains(target_mod.as_str()) {
                return false;
            }
        }

        let payload = if self.with_nul {
            const ZERO_NUL: [u8; 16] = [0u8; 16];
            let nul_bytes = usize::from(self.width / 8);
            let Some(stripped) = raw_bytes.strip_suffix(&ZERO_NUL[..nul_bytes]) else {
                return false;
            };
            stripped
        } else {
            raw_bytes
        };

        let len = payload.len();
        if len < self.effective_min_len || self.effective_max_len.is_some_and(|max| len > max) {
            return false;
        }
        if !self.compiled_subbytes.is_empty()
            && !self
                .compiled_subbytes
                .iter()
                .any(|finder| finder.find(payload).is_some())
        {
            return false;
        }
        if let Some(re) = &self.compiled_regex {
            return re.is_match(payload);
        }
        true
    }
}

/// 按 `width` 将字符串编码为机器端序字节序列。
fn encode_substr_ne_bytes(s: &str, width: u8) -> Vec<u8> {
    match width {
        8 => s.as_bytes().to_vec(),
        16 => s.encode_utf16().flat_map(u16::to_ne_bytes).collect(),
        32 => s.chars().flat_map(|c| (c as u32).to_ne_bytes()).collect(),
        64 => s.chars().flat_map(|c| (c as u64).to_ne_bytes()).collect(),
        128 => s.chars().flat_map(|c| (c as u128).to_ne_bytes()).collect(),
        _ => unreachable!("width 已在 finalize_rule 校验"),
    }
}

/// 按 `width` 校验范围并展开为机器端序字节序列；失败返回越界元素下标。
fn encode_subarr_ne_bytes(items: &[u128], width: u8) -> Result<Vec<u8>, usize> {
    let elem_bytes = usize::from(width / 8);
    let mut out = Vec::with_capacity(items.len() * elem_bytes);
    for (idx, &v) in items.iter().enumerate() {
        match width {
            8 => {
                let x = u8::try_from(v).map_err(|_| idx)?;
                out.extend_from_slice(&x.to_ne_bytes());
            }
            16 => {
                let x = u16::try_from(v).map_err(|_| idx)?;
                out.extend_from_slice(&x.to_ne_bytes());
            }
            32 => {
                let x = u32::try_from(v).map_err(|_| idx)?;
                out.extend_from_slice(&x.to_ne_bytes());
            }
            64 => {
                let x = u64::try_from(v).map_err(|_| idx)?;
                out.extend_from_slice(&x.to_ne_bytes());
            }
            128 => {
                out.extend_from_slice(&v.to_ne_bytes());
            }
            _ => unreachable!("width 已在 finalize_rule 校验"),
        }
    }
    Ok(out)
}

#[inline]
fn clamp_level(context: &str, level: u8) -> u8 {
    if !(MIN_OBF_LEVEL..=MAX_OBF_LEVEL).contains(&level) {
        let clamped = level.clamp(MIN_OBF_LEVEL, MAX_OBF_LEVEL);
        pwarn!(
            TAG,
            "[slice_obfuscation] {} = {} 超出 {}..={} 范围，已调整为 {}。",
            context,
            level,
            MIN_OBF_LEVEL,
            MAX_OBF_LEVEL,
            clamped
        );
        clamped
    } else {
        level
    }
}

/// 兼容 TOML 整数与 `"0x..."` / 十进制字符串的 `u128` 反序列化器。
struct FlexU128(u128);

impl<'de> Deserialize<'de> for FlexU128 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct FlexU128Visitor;

        impl Visitor<'_> for FlexU128Visitor {
            type Value = FlexU128;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("无符号整数或十六进制/十进制数字字符串")
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                u128::try_from(v)
                    .map(FlexU128)
                    .map_err(|_| E::custom("subarr 元素不能为负数"))
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(FlexU128(u128::from(v)))
            }

            fn visit_u128<E: de::Error>(self, v: u128) -> Result<Self::Value, E> {
                Ok(FlexU128(v))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                let cleaned: String = v.trim().chars().filter(|&c| c != '_').collect();
                let parsed = if let Some(hex) = cleaned
                    .strip_prefix("0x")
                    .or_else(|| cleaned.strip_prefix("0X"))
                {
                    u128::from_str_radix(hex, 16)
                } else {
                    cleaned.parse::<u128>()
                };
                parsed.map(FlexU128).map_err(E::custom)
            }
        }

        deserializer.deserialize_any(FlexU128Visitor)
    }
}

fn deserialize_u128_vec<'de, D>(deserializer: D) -> Result<Vec<u128>, D::Error>
where
    D: Deserializer<'de>,
{
    struct VecVisitor;

    impl<'de> Visitor<'de> for VecVisitor {
        type Value = Vec<u128>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("整数数组")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
            while let Some(FlexU128(item)) = seq.next_element::<FlexU128>()? {
                out.push(item);
            }
            Ok(out)
        }
    }

    deserializer.deserialize_seq(VecVisitor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_and_decide_default_width_8() {
        let toml_str = r#"
            stack_budget = 8192
            other_pct = 0
            other_level = 1

            [[rules]]
            name = "InternalSecretKey"
            min_len = 24
            max_len = 256
            substr = ["sk-live-", "sk-test-"]
            regex = 'sk-(?:live|test)-[0-9a-zA-Z]{16,64}'
            exclude = false
            level = 3

            [[rules]]
            name = "Base64Rule"
            subb64 = ["c2stbGl2ZS0="] # "sk-live-"
            level = 2

            [[rules]]
            name = "ExcludeDummyKey"
            subarr = [0x73, 0x6b, 0x2d, 0x6c, 0x69, 0x76, 0x65, 0x2d, 0x30, 0x30] # "sk-live-00"
            exclude = true

            [[rules]]
            name = "LegacyObfstr"
            substr = ["legacy-obfstr-"]
            level = 0
        "#;
        let mut cfg: SliceObfuscationConfig = toml::from_str(toml_str).unwrap();
        cfg.finalize();
        assert_eq!(cfg.stack_budget, 8192);
        assert_eq!(cfg.rules.len(), 4);
        assert!(cfg.rules.iter().all(|r| r.width == 8));

        let valid_key = b"Bearer sk-live-1234567890abcdef12345678";
        assert_eq!(cfg.decide(valid_key, None), Some(3));

        let excluded_key = b"Bearer sk-live-0034567890abcdef12345678";
        assert_eq!(cfg.decide(excluded_key, None), None);

        let short_key = b"sk-live-short";
        assert_eq!(cfg.decide(short_key, None), Some(2));

        assert_eq!(cfg.decide(b"hello world", None), None);

        let legacy = b"prefix legacy-obfstr-0123456789abcdef";
        assert_eq!(cfg.decide(legacy, None), Some(0));
    }

    #[test]
    fn test_multi_width_single_width_per_rule() {
        let toml_str = r#"
            other_pct = 0

            [[rules]]
            name = "Win32WideDll"
            width = 16
            substr = ["kernel32"]
            with_nul = true
            level = 2

            [[rules]]
            name = "Utf32Codepoints"
            width = 32
            substr = ["ABC"]
            level = 2

            [[rules]]
            name = "ChaCha20SigmaDwords"
            width = 32
            subarr = [0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]
            level = 3

            [[rules]]
            name = "MagicQwordsHexStr"
            width = 64
            subarr = ["0xfedcba9876543210"]
            level = 3

            [[rules]]
            name = "AesRoundKeyDqwords"
            width = 128
            subarr = ["0x0123456789abcdef_fedcba9876543210"]
            level = 3

            [[rules]]
            name = "LegacyWide"
            width = 16
            substr = ["obf0"]
            level = 0
        "#;
        let mut cfg: SliceObfuscationConfig = toml::from_str(toml_str).unwrap();
        cfg.finalize();
        assert_eq!(cfg.rules.len(), 6);

        // 1. width = 16 (UTF-16 + 0u16 NUL)
        let wide_dll: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        assert_eq!(cfg.decide(&wide_dll, None), Some(2));
        let wide_no_nul: Vec<u16> = "kernel32.dll".encode_utf16().collect();
        assert_eq!(cfg.decide(&wide_no_nul, None), None);
        // 相同 ASCII 文本以 u8 传入不会命中 width = 16 规则
        assert_eq!(cfg.decide(b"kernel32.dll\0", None), None);

        // 2. width = 32 (Unicode 码点数组)
        let codepoints: [u32; 4] = ['A' as u32, 'B' as u32, 'C' as u32, 'D' as u32];
        assert_eq!(cfg.decide(&codepoints, None), Some(2));

        // 3. width = 32 (ChaCha20 常量)
        let chacha_const: [u32; 4] = [0x61707865, 0x3320646e, 0x79622d32, 0x6b206574];
        assert_eq!(cfg.decide(&chacha_const, None), Some(3));

        // 4. width = 64 (> i64::MAX 的十六进制字符串)
        let qwords: [u64; 2] = [0x1111_2222_3333_4444, 0xfedc_ba98_7654_3210];
        assert_eq!(cfg.decide(&qwords, None), Some(3));

        // 5. width = 128
        let dqwords: [u128; 1] = [0x0123_4567_89ab_cdef_fedc_ba98_7654_3210];
        assert_eq!(cfg.decide(&dqwords, None), Some(3));

        // 6. level = 0 不改变宽元素匹配，只改变后续生成后端
        let legacy_wide: Vec<u16> = "prefix-obf0-value".encode_utf16().collect();
        assert_eq!(cfg.decide(&legacy_wide, None), Some(0));
    }

    #[test]
    fn test_max_bytes_and_wide_sampling() {
        let toml_str = r#"
            other_pct = 0
            other_pct_wide = 100
            other_level = 2
            max_bytes = 8
        "#;
        let mut cfg: SliceObfuscationConfig = toml::from_str(toml_str).unwrap();
        cfg.finalize();
        // 16-bit 元素 4 个 = 8 字节，命中 other_pct_wide。
        assert_eq!(cfg.decide(&[0u16; 4], None), Some(2));
        // 超过 max_bytes 的常量不参与抽样。
        assert_eq!(cfg.decide(&[0u16; 5], None), None);
        // 8-bit 仍只看 other_pct（为 0）。
        assert_eq!(cfg.decide(b"12345678", None), None);

        let override_toml = r#"
            other_pct = 0
            max_bytes = 8
            [[rules]]
            name = "BigRule"
            substr = ["ABC"]
            max_bytes = 0
            level = 3
        "#;
        let mut override_cfg: SliceObfuscationConfig = toml::from_str(override_toml).unwrap();
        override_cfg.finalize();
        assert_eq!(
            override_cfg.decide(b"ABC0123456789abcdef", None),
            Some(3),
            "规则级 max_bytes = 0 应覆盖全局上限"
        );
    }

    #[test]
    fn test_zero_min_len_is_normalized_to_one() {
        let toml_str = r#"
            [[rules]]
            name = "ZeroMin"
            min_len = 0
            substr = ["a"]
        "#;
        let mut cfg: SliceObfuscationConfig = toml::from_str(toml_str).unwrap();
        cfg.finalize();
        assert_eq!(cfg.rules.len(), 1);
        assert_eq!(cfg.rules[0].name, "ZeroMin");
        assert_eq!(cfg.rules[0].min_len, Some(1));
        assert_eq!(cfg.rules[0].effective_min_len, 1);
    }

    #[test]
    fn test_invalid_rules_filtered() {
        let toml_str = r#"
            # 1. 不支持的位宽
            [[rules]]
            name = "UnsupportedWidth24"
            width = 24
            substr = ["abc"]

            # 2. subarr 元素超出 width = 8 范围
            [[rules]]
            name = "SubarrOverflowU8"
            width = 8
            subarr = [0x61, 0x100]

            # 3. width = 16 + with_nul = true，subarr 以 0x0000 结尾 -> 冲突
            [[rules]]
            name = "ConflictWideNul"
            width = 16
            subarr = [0x0041, 0x0000]
            with_nul = true

            # 4. substr 与 subarr 同时配置 -> 冲突
            [[rules]]
            name = "MultipleSubFilters"
            substr = ["abc"]
            subarr = [0x61, 0x62, 0x63]

            # 5. width = 16 + with_nul = true，subarr = [0x0041]（小端末尾仅 1 字节为 0，非 2 字节 NUL）-> 合法保留
            [[rules]]
            name = "ValidWideCharPrefix"
            width = 16
            subarr = [0x0041]
            with_nul = true
        "#;
        let mut cfg: SliceObfuscationConfig = toml::from_str(toml_str).unwrap();
        cfg.finalize();
        assert_eq!(cfg.rules.len(), 1);
        assert_eq!(cfg.rules[0].name, "ValidWideCharPrefix");
    }
}
