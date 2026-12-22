// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/mixed_boolean_arithmetic.rs

//! `[mixed_boolean_arithmetic]` 配置段：纯 MBA 标量/向量指令替换；函数选择复用
//! [`super::target_func::TargetFuncConfig`]，未命中规则时由 `other_pct` 决定。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

/// `target_func` 规则中 `mixed_boolean_arithmetic` 的专有覆盖配置。
///
/// 未设置的字段回退到全局 `[mixed_boolean_arithmetic]` 配置；`enabled` 与
/// `other_pct` 只属于全局 Pass 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MixedBooleanArithmeticRuleConfig {
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub skip_total_insts: Option<usize>,
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_replaced_insts: Option<usize>,
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub inst_pct: Option<u8>,
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub min_bitwidth: Option<usize>,
    pub simd_enabled: Option<bool>,
    pub poison_refinement_enabled: Option<bool>,
}

impl MixedBooleanArithmeticRuleConfig {
    /// 将规则覆盖字段叠加到全局配置上，生成单个函数的有效配置。
    pub fn resolve(&self, base: &MixedBooleanArithmeticConfig) -> MixedBooleanArithmeticConfig {
        let mut cfg = base.clone();
        if let Some(v) = self.skip_total_insts {
            cfg.skip_total_insts = v;
        }
        if let Some(v) = self.max_replaced_insts {
            cfg.max_replaced_insts = v;
        }
        if let Some(v) = self.inst_pct {
            cfg.inst_pct = v;
        }
        if let Some(v) = self.min_bitwidth {
            cfg.min_bitwidth = v;
        }
        if let Some(v) = self.simd_enabled {
            cfg.simd_enabled = v;
        }
        if let Some(v) = self.poison_refinement_enabled {
            cfg.poison_refinement_enabled = v;
        }
        cfg
    }

    pub(super) fn finalize(&mut self, rule_index: usize) {
        let context =
            format!("[[target_func.rules]] #{rule_index} passes.mixed_boolean_arithmetic");

        if let Some(v) = self.max_replaced_insts
            && v == 0
        {
            pwarn!(
                TAG,
                "{} max_replaced_insts = 0 无意义，已修正为 1。",
                context
            );
            self.max_replaced_insts = Some(1);
        }
        if let Some(v) = self.inst_pct {
            self.inst_pct = Some(clamp_pct(&context, "inst_pct", v));
        }
        if let Some(v) = self.min_bitwidth
            && v < 2
        {
            pwarn!(TAG, "{} min_bitwidth = {} 过小，已修正为 2。", context, v);
            self.min_bitwidth = Some(2);
        } else if let Some(v) = self.min_bitwidth
            && v > 64
        {
            pwarn!(
                TAG,
                "{} min_bitwidth = {} 超出上限 64，已截断为 64。",
                context,
                v
            );
            self.min_bitwidth = Some(64);
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MixedBooleanArithmeticConfig {
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与替换的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_pct: u8,
    /// 函数原始指令总数超过该值时整函数跳过（安全阀）；`0` 表示跳过所有非空函数。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub skip_total_insts: usize,
    /// 单函数最多成功替换的原始候选指令数（安全阀）；`0` 修正为 1。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub max_replaced_insts: usize,
    /// 候选二元/比较指令被替换的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub inst_pct: u8,
    /// 参与替换的最小整数位宽（`2..=64`，越界截断）；向量按元素位宽判断。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub min_bitwidth: usize,
    /// 是否启用整数向量（SIMD）指令的 MBA 替换。
    pub simd_enabled: bool,
    /// 是否允许将带 `nsw`/`nuw` 的 `add`/`sub` 与带 `disjoint` 的 `or`
    /// 通过无 flag 的包裹算术做合法 poison refinement（默认启用）。
    pub poison_refinement_enabled: bool,
}

impl Default for MixedBooleanArithmeticConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 55,
            skip_total_insts: 20000,
            max_replaced_insts: 4096,
            inst_pct: 80,
            min_bitwidth: 8,
            simd_enabled: true,
            poison_refinement_enabled: true,
        }
    }
}

impl MixedBooleanArithmeticConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }

        self.other_pct = clamp_pct("[mixed_boolean_arithmetic]", "other_pct", self.other_pct);
        self.inst_pct = clamp_pct("[mixed_boolean_arithmetic]", "inst_pct", self.inst_pct);

        if self.max_replaced_insts == 0 {
            pwarn!(
                TAG,
                "[mixed_boolean_arithmetic] max_replaced_insts = 0 无意义，已修正为 1。"
            );
            self.max_replaced_insts = 1;
        }
        if self.min_bitwidth < 2 {
            pwarn!(
                TAG,
                "[mixed_boolean_arithmetic] min_bitwidth = {} 过小，已修正为 2。",
                self.min_bitwidth
            );
            self.min_bitwidth = 2;
        } else if self.min_bitwidth > 64 {
            pwarn!(
                TAG,
                "[mixed_boolean_arithmetic] min_bitwidth = {} 超出上限 64，已截断为 64。",
                self.min_bitwidth
            );
            self.min_bitwidth = 64;
        }
    }
}

fn clamp_pct(context: &str, field: &str, value: u8) -> u8 {
    if value > 100 {
        pwarn!(
            TAG,
            "{} {} = {} 超出 0..=100 范围，已截断为 100。",
            context,
            field,
            value
        );
        100
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finalize_clamps_percentages_and_limits() {
        let mut cfg = MixedBooleanArithmeticConfig {
            other_pct: 150,
            inst_pct: 120,
            skip_total_insts: 0,
            max_replaced_insts: 0,
            min_bitwidth: 1,
            ..Default::default()
        };
        cfg.finalize();
        assert_eq!(cfg.other_pct, 100);
        assert_eq!(cfg.inst_pct, 100);
        assert_eq!(cfg.skip_total_insts, 0);
        assert_eq!(cfg.max_replaced_insts, 1);
        assert_eq!(cfg.min_bitwidth, 2);
    }

    #[test]
    fn finalize_clamps_min_bitwidth_upper_bound() {
        let mut cfg = MixedBooleanArithmeticConfig {
            min_bitwidth: 128,
            ..Default::default()
        };
        cfg.finalize();
        assert_eq!(cfg.min_bitwidth, 64);

        let mut rule = MixedBooleanArithmeticRuleConfig {
            min_bitwidth: Some(128),
            ..Default::default()
        };
        rule.finalize(0);
        assert_eq!(rule.min_bitwidth, Some(64));
    }

    #[test]
    fn rule_resolve_overlays_only_set_fields() {
        let base = MixedBooleanArithmeticConfig::default();
        let rule = MixedBooleanArithmeticRuleConfig {
            skip_total_insts: Some(64),
            max_replaced_insts: Some(129),
            inst_pct: Some(100),
            min_bitwidth: Some(16),
            simd_enabled: Some(false),
            poison_refinement_enabled: Some(false),
        };
        let resolved = rule.resolve(&base);
        assert_eq!(resolved.skip_total_insts, 64);
        assert_eq!(resolved.max_replaced_insts, 129);
        assert_eq!(resolved.inst_pct, 100);
        assert_eq!(resolved.min_bitwidth, 16);
        assert!(!resolved.simd_enabled);
        assert!(!resolved.poison_refinement_enabled);
        assert_eq!(resolved.other_pct, base.other_pct);
    }

    #[test]
    fn rejects_removed_fields_and_unknown_fields() {
        for raw in [
            "const_pct = 35",
            "add_xorand_weight = 50",
            "sub_vianeg_weight = 7",
            "max_total_insts = 20000",
            "unknown_field = 1",
        ] {
            assert!(
                toml::from_str::<MixedBooleanArithmeticConfig>(raw).is_err(),
                "全局配置应拒绝已移除或未知字段: {raw}"
            );
            assert!(
                toml::from_str::<MixedBooleanArithmeticRuleConfig>(raw).is_err(),
                "规则配置应拒绝已移除或未知字段: {raw}"
            );
        }
    }
}
