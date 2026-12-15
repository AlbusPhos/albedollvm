// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/slice_obfuscation.rs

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
/// 默认元素位宽：8-bit
pub const DEFAULT_BIT_WIDTH: u8 = 8;
/// 默认单函数栈解密空间预算：4 KiB
pub const DEFAULT_STACK_BUDGET: usize = 4096;
/// 单函数栈解密空间预算安全上限：64 KiB（防止栈帧过度膨胀导致 Stack Overflow）
pub const MAX_STACK_BUDGET: usize = 64 * 1024;

const fn default_enabled() -> bool {
    true
}
const fn default_stack_budget() -> usize {
    DEFAULT_STACK_BUDGET
}
const fn default_level() -> u8 {
    1
}
const fn default_width() -> u8 {
    DEFAULT_BIT_WIDTH
}

#[inline]
const fn is_valid_bit_width(width: u8) -> bool {
    matches!(width, 8 | 16 | 32 | 64 | 128)
}

/// 支持按机器端序零拷贝重解释为字节串的基元类型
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
#[serde(default)]
pub struct SliceObfuscationConfig {
    /// 是否启用 SliceObfuscation Pass（默认 true）
    pub enabled: bool,
    /// 单函数非 Lazy 栈解密的最大字节预算（默认 4096；设为 0 则禁用栈解密，全部使用 Lazy 静态堆模式）
    pub stack_budget: usize,
    /// 对未命中任何规则的其他 8-bit 字节串，按该百分比概率 (0..=100) 启用混淆
    pub other_pct: u8,
    /// `other_pct` 抽样命中时使用的混淆等级：`0` 为传统 `obfstr`，`1..=3` 为 `obfstr2`
    pub other_level: u8,
    /// 显式常量数组匹配规则列表：`[[slice_obfuscation.rules]]` / `[[slice_obfuscation.rule]]`
    #[serde(alias = "rule")]
    pub rules: Vec<SliceRuleConfig>,
}

impl Default for SliceObfuscationConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            stack_budget: default_stack_budget(),
            other_pct: 0,
            other_level: default_level(),
            rules: Vec::new(),
        }
    }
}

/// 单条多态常量数组匹配规则：`[[slice_obfuscation.rules]]`
#[derive(Debug, Clone, Deserialize)]
pub struct SliceRuleConfig {
    /// 规则名称（用于日志追踪）
    #[serde(default)]
    pub name: String,
    /// 目标数组元素位宽（支持 8 / 16 / 32 / 64 / 128，默认 8）
    #[serde(default = "default_width")]
    pub width: u8,
    /// 可选：目标载荷的精确字节长度（不含 `with_nul` 指定的结尾 NUL，与 `min_len` / `max_len` 互斥）
    #[serde(default)]
    pub len: Option<usize>,
    /// 可选：目标载荷的最小字节长度（未指定 `len` 时默认下界为 1）
    #[serde(default)]
    pub min_len: Option<usize>,
    /// 可选：目标载荷的最大字节长度（不填则无上限）
    #[serde(default)]
    pub max_len: Option<usize>,
    /// 可选：限定匹配的 LLVM 模块名子串（如 `"my_crate"`）
    #[serde(default)]
    pub module: Option<String>,
    /// 可选预筛方式 1：字符串子序列列表（按 `width` 自动编码为 UTF-8 / UTF-16 / 码点数组的机器端序字节）
    #[serde(default)]
    pub substr: Vec<String>,
    /// 可选预筛方式 2：Base64 编码的原始字节子序列列表
    #[serde(default)]
    pub subb64: Vec<String>,
    /// 可选预筛方式 3：按 `width` 解析的元素数组（支持整数或 `"0x..."` 字符串，按机器端序展开）
    #[serde(default, deserialize_with = "deserialize_u128_vec")]
    pub subarr: Vec<u128>,
    /// 可选：完整字节正则表达式（针对机器端序字节流匹配）
    #[serde(default)]
    pub regex: Option<String>,
    /// 是否要求目标数组以元素级 NUL (`0`) 结尾（按 `width / 8` 字节剥离；默认 false）
    #[serde(default)]
    pub with_nul: bool,
    /// 控制是排除 (`true`) 还是启用 (`false`，默认)
    #[serde(default)]
    pub exclude: bool,
    /// 命中该规则时使用的混淆等级：`0` 为传统 `obfstr`，`1..=3` 为 `obfstr2`（默认 1）
    #[serde(default = "default_level")]
    pub level: u8,

    /// finalize 阶段归一化后的最小字节长度下界
    #[serde(skip)]
    effective_min_len: usize,
    /// finalize 阶段归一化后的最大字节长度上界
    #[serde(skip)]
    effective_max_len: Option<usize>,
    /// finalize 阶段预构建的 SIMD 字节子序列搜索器集合（为空表示跳过子序列预筛）
    #[serde(skip)]
    compiled_subbytes: Vec<Finder<'static>>,
    /// finalize 阶段预编译的字节正则表达式
    #[serde(skip)]
    compiled_regex: Option<BytesRegex>,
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
        if self.other_pct > 100 {
            pwarn!(
                TAG,
                "[slice_obfuscation] other_pct = {} 超出 0..=100 范围，已截断为 100。",
                self.other_pct
            );
            self.other_pct = 100;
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

    /// 泛型决策入口：支持 `&[u8]`、`&[u16]`、`&[u32]`、`&[u64]`、`&[u128]`，
    /// 统一按机器端序零拷贝转换为字节序列进行匹配。
    #[inline]
    pub fn decide<T: ObfDataElement>(&self, data: &[T], module: Option<&str>) -> Option<u8> {
        if data.is_empty() {
            return None;
        }
        self.decide_raw(T::as_ne_bytes(data), T::BIT_WIDTH, module)
    }

    /// 非泛型核心决策入口：给定机器端序原始字节 `raw_bytes`、元素位宽 `bit_width` 及模块名 `module`，
    /// 返回 `Some(level)` 表示应混淆：`0` 使用传统 `obfstr`，`1..=3` 使用 `obfstr2`；`None` 表示跳过。
    pub fn decide_raw(&self, raw_bytes: &[u8], bit_width: u8, module: Option<&str>) -> Option<u8> {
        if !self.enabled || raw_bytes.is_empty() || !is_valid_bit_width(bit_width) {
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

        // 未命中显式规则时，other_pct 仅对 8-bit 字节串抽样
        if bit_width != DEFAULT_BIT_WIDTH || self.other_pct == 0 {
            return None;
        }
        if random_range(1..=100u8) <= self.other_pct {
            pdebug!(
                TAG,
                "[slice_obfuscation] 字节串 (bytes={}, module={:?}) 命中 other_pct ({}%) 概率抽样，level = {}。",
                raw_bytes.len(),
                module,
                self.other_pct,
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
        // 0. 校验位宽合法性（仅支持 8 / 16 / 32 / 64 / 128）
        if !is_valid_bit_width(self.width) {
            pwarn!(
                TAG,
                "[[slice_obfuscation.rules]] 规则 '{}' 的 width = {} 不合法（仅支持 8, 16, 32, 64, 128），已忽略。",
                self.name,
                self.width
            );
            return false;
        }

        // 1. 校验字节长度参数互斥与合法性（len 与 min_len / max_len 互斥）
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

        // 2. 校验混淆等级 (0..=3)
        self.level = clamp_level(&format!("规则 '{}' level", self.name), self.level);

        // 3. 归一化可选的 module 字段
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

        // 4. 校验可选预筛方式：substr / subb64 / subarr 至多启用其一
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
                for b64 in &self.subb64 {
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
                        Err(err) => {
                            pwarn!(
                                TAG,
                                "[[slice_obfuscation.rules]] 规则 '{}' 的 subb64 ('{}') 解码失败 ({})，已忽略该规则。",
                                self.name,
                                b64,
                                err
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
                    Err(bad_val) => {
                        pwarn!(
                            TAG,
                            "[[slice_obfuscation.rules]] 规则 '{}' 的 subarr 元素 {:#x} 超出 {}-bit 无符号整数范围，已忽略。",
                            self.name,
                            bad_val,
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

            // 利用最短预筛子序列字节长度自动收紧长度下界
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

        // 5. 预编译可选的 bytes::Regex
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
                    pwarn!(
                        TAG,
                        "[[slice_obfuscation.rules]] 规则 '{}' 的正则 '{}' 编译失败: {}，已忽略。",
                        self.name,
                        pattern,
                        err
                    );
                    return false;
                }
            }
        }

        // 6. 校验“子序列、正则、模块”三者至少配置一个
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

    /// 泛型多级漏斗匹配入口
    #[inline]
    pub fn matches<T: ObfDataElement>(&self, data: &[T], module: Option<&str>) -> bool {
        self.matches_raw(T::as_ne_bytes(data), T::BIT_WIDTH, module)
    }

    /// 非泛型多级漏斗匹配：位宽过滤 -> 模块过滤 -> 元素级 NUL 剥离 -> 字节长度预筛 -> SIMD 预筛 -> 正则精筛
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

/// 按规则配置的 `width` 将字符串编码为机器端序字节序列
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

/// 按规则配置的 `width` 校验元素范围并将整数数组展开为机器端序字节序列
fn encode_subarr_ne_bytes(items: &[u128], width: u8) -> Result<Vec<u8>, u128> {
    let elem_bytes = usize::from(width / 8);
    let mut out = Vec::with_capacity(items.len() * elem_bytes);
    for &v in items {
        match width {
            8 => {
                let x = u8::try_from(v).map_err(|_| v)?;
                out.extend_from_slice(&x.to_ne_bytes());
            }
            16 => {
                let x = u16::try_from(v).map_err(|_| v)?;
                out.extend_from_slice(&x.to_ne_bytes());
            }
            32 => {
                let x = u32::try_from(v).map_err(|_| v)?;
                out.extend_from_slice(&x.to_ne_bytes());
            }
            64 => {
                let x = u64::try_from(v).map_err(|_| v)?;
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

/// 兼容 TOML 原生整数与 `"0x..."` / 十进制字符串的 `u128` 反序列化器（规避 TOML `i64` 范围限制）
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
