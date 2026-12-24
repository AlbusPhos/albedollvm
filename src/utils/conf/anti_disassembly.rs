// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/anti_disassembly.rs

//! `[anti_disassembly]` 配置段：反反汇编模板注入；函数选择复用
//! [`super::target_func::TargetFuncConfig`]，未命中规则时由 `other_pct` 决定。
//!
//! 入口块通过安全检查时执行入口注入；入口块不满足条件时，`entry_required = true`
//! 跳过整函数，`false` 仅尝试中间注入点。`insert_count_max` / `insert_pct` 只控制
//! 入口之外的额外中间注入点。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

const MIN_ASM_COUNT: u8 = 1;
const MAX_ASM_COUNT: u8 = 8;
const MIN_ASM_GARBAGE: u8 = 1;
const MAX_ASM_GARBAGE: u8 = 64;
const MAX_INSERT_COUNT: usize = 128;

/// `target_func` 规则中 `anti_disassembly` 的专有覆盖配置。
///
/// 未设置的字段回退到全局 `[anti_disassembly]` 配置；`enabled`、`other_pct` 与
/// `entry_required` 只属于全局 Pass 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AntiDisassemblyRuleConfig {
    /// 入口之外的额外中间注入点上限（不含入口注入）；`0` 表示不追加中间注入点，
    /// 允许范围 `0..=128`，越界截断。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub insert_count_max: Option<usize>,
    /// 已选中的函数追加中间注入点的概率 (0..=100)，仅 `insert_count_max > 0` 时生效。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub insert_pct: Option<u8>,
    /// 传给 `anti_disassembly!(count = ...)` 的每个注入点 gadget 数量，允许范围 `1..=8`。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub asm_count: Option<u8>,
    /// 传给 `anti_disassembly!(garbage = ...)` 的垃圾字节基准大小，允许范围 `1..=64`。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub asm_garbage: Option<u8>,
}

impl AntiDisassemblyRuleConfig {
    /// 将规则覆盖字段叠加到全局配置上，生成单个函数的有效配置。
    pub fn resolve(&self, base: &AntiDisassemblyConfig) -> AntiDisassemblyConfig {
        let mut cfg = base.clone();
        if let Some(v) = self.insert_count_max {
            cfg.insert_count_max = v;
        }
        if let Some(v) = self.insert_pct {
            cfg.insert_pct = v;
        }
        if let Some(v) = self.asm_count {
            cfg.asm_count = v;
        }
        if let Some(v) = self.asm_garbage {
            cfg.asm_garbage = v;
        }
        cfg
    }

    pub(super) fn finalize(&mut self, rule_index: usize) {
        let context = format!("[[target_func.rules]] #{rule_index} passes.anti_disassembly");

        if let Some(v) = self.insert_count_max
            && v > MAX_INSERT_COUNT
        {
            pwarn!(
                TAG,
                "{} insert_count_max = {} 超出允许范围 (0..={})，已调整为 {}。",
                context,
                v,
                MAX_INSERT_COUNT,
                MAX_INSERT_COUNT
            );
            self.insert_count_max = Some(MAX_INSERT_COUNT);
        }
        if let Some(v) = self.insert_pct {
            self.insert_pct = Some(clamp_u8(
                &context,
                "insert_pct",
                v,
                0,
                100,
                "超出 0..=100 范围",
            ));
        }
        if let Some(v) = self.asm_count {
            self.asm_count = Some(clamp_u8(
                &context,
                "asm_count",
                v,
                MIN_ASM_COUNT,
                MAX_ASM_COUNT,
                "超出允许范围",
            ));
        }
        if let Some(v) = self.asm_garbage {
            self.asm_garbage = Some(clamp_u8(
                &context,
                "asm_garbage",
                v,
                MIN_ASM_GARBAGE,
                MAX_ASM_GARBAGE,
                "超出允许范围",
            ));
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AntiDisassemblyConfig {
    /// 是否启用该 Pass（关闭时输出跳过日志并返回）。
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与注入的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_pct: u8,
    /// 入口之外的额外中间注入点上限；`0` 表示不追加中间注入点，允许范围 `0..=128`，越界截断。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub insert_count_max: usize,
    /// 已选中的函数追加中间注入点的概率 (0..=100)，仅 `insert_count_max > 0` 时生效。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub insert_pct: u8,
    /// 传给 `anti_disassembly!(count = ...)` 的每个注入点 gadget 数量，允许范围 `1..=8`。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub asm_count: u8,
    /// 传给 `anti_disassembly!(garbage = ...)` 的垃圾字节基准大小，允许范围 `1..=64`。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub asm_garbage: u8,
    /// 入口块不满足注入条件时是否跳过整函数（默认 `true`；`false` 时仅放弃入口
    /// 注入并继续尝试中间注入点）。
    pub entry_required: bool,
}

impl Default for AntiDisassemblyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 55,
            insert_count_max: 5,
            insert_pct: 50,
            asm_count: 2,
            asm_garbage: 12,
            entry_required: true,
        }
    }
}

impl AntiDisassemblyConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }

        self.other_pct = clamp_u8(
            "[anti_disassembly]",
            "other_pct",
            self.other_pct,
            0,
            100,
            "超出 0..=100 范围",
        );
        self.insert_pct = clamp_u8(
            "[anti_disassembly]",
            "insert_pct",
            self.insert_pct,
            0,
            100,
            "超出 0..=100 范围",
        );
        if self.insert_count_max > MAX_INSERT_COUNT {
            pwarn!(
                TAG,
                "[anti_disassembly] insert_count_max = {} 超出允许范围 (0..={})，已调整为 {}。",
                self.insert_count_max,
                MAX_INSERT_COUNT,
                MAX_INSERT_COUNT
            );
            self.insert_count_max = MAX_INSERT_COUNT;
        }
        self.asm_count = clamp_u8(
            "[anti_disassembly]",
            "asm_count",
            self.asm_count,
            MIN_ASM_COUNT,
            MAX_ASM_COUNT,
            "超出允许范围",
        );
        self.asm_garbage = clamp_u8(
            "[anti_disassembly]",
            "asm_garbage",
            self.asm_garbage,
            MIN_ASM_GARBAGE,
            MAX_ASM_GARBAGE,
            "超出允许范围",
        );
    }
}

fn clamp_u8(context: &str, field: &str, value: u8, min: u8, max: u8, reason: &str) -> u8 {
    if value < min || value > max {
        let clamped = value.clamp(min, max);
        pwarn!(
            TAG,
            "{} {} = {} {} ({}..={})，已调整为 {}。",
            context,
            field,
            value,
            reason,
            min,
            max,
            clamped
        );
        clamped
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finalize_allows_zero_insert_count_max_and_clamps_fields() {
        let mut cfg = AntiDisassemblyConfig {
            insert_count_max: 0,
            insert_pct: 150,
            asm_count: 99,
            asm_garbage: 0,
            ..Default::default()
        };
        cfg.finalize();
        assert_eq!(cfg.insert_count_max, 0);
        assert_eq!(cfg.insert_pct, 100);
        assert_eq!(cfg.asm_count, MAX_ASM_COUNT);
        assert_eq!(cfg.asm_garbage, MIN_ASM_GARBAGE);

        let mut too_many = AntiDisassemblyConfig {
            insert_count_max: MAX_INSERT_COUNT + 1,
            ..Default::default()
        };
        too_many.finalize();
        assert_eq!(too_many.insert_count_max, MAX_INSERT_COUNT);
    }

    #[test]
    fn rejects_legacy_field_names() {
        for raw in [
            "max_sites_per_function = 1",
            "block_pct = 100",
            "count = 1",
            "garbage = 8",
        ] {
            assert!(
                toml::from_str::<AntiDisassemblyConfig>(raw).is_err(),
                "旧字段应被拒绝: {raw}"
            );
        }
    }
}
