// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/affine_encoding.rs

//! `[affine_encoding]` 配置段：模 `2^n` 仿射编码运算替换；函数选择复用
//! [`super::target_func::TargetFuncConfig`]，未命中规则时由 `other_pct` 决定。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

/// `target_func` 规则中 `affine_encoding` 的专有覆盖配置。
///
/// 未设置的字段回退到全局 `[affine_encoding]` 配置；`enabled` 与 `other_pct`
/// 只属于全局 Pass 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AffineEncodingRuleConfig {
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub skip_total_insts: Option<usize>,
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_replaced_insts: Option<usize>,
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub min_bitwidth: Option<usize>,
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub encode_pct: Option<u8>,
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub rekey_pct: Option<u8>,
}

impl AffineEncodingRuleConfig {
    /// 将规则覆盖字段叠加到全局配置上，生成单个函数的有效配置。
    pub fn resolve(&self, base: &AffineEncodingConfig) -> AffineEncodingConfig {
        let mut cfg = base.clone();
        if let Some(v) = self.skip_total_insts {
            cfg.skip_total_insts = v;
        }
        if let Some(v) = self.max_replaced_insts {
            cfg.max_replaced_insts = v;
        }
        if let Some(v) = self.min_bitwidth {
            cfg.min_bitwidth = v;
        }
        if let Some(v) = self.encode_pct {
            cfg.encode_pct = v;
        }
        if let Some(v) = self.rekey_pct {
            cfg.rekey_pct = v;
        }
        cfg
    }

    pub(super) fn finalize(&mut self, rule_index: usize) {
        let context = format!("[[target_func.rules]] #{rule_index} passes.affine_encoding");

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
        if let Some(v) = self.encode_pct {
            self.encode_pct = Some(clamp_pct(&context, "encode_pct", v));
        }
        if let Some(v) = self.rekey_pct {
            self.rekey_pct = Some(clamp_pct(&context, "rekey_pct", v));
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AffineEncodingConfig {
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与编码的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_pct: u8,
    /// 函数原始指令总数超过该值时整函数跳过（安全阀）；`0` 表示跳过所有非空函数。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub skip_total_insts: usize,
    /// 单函数最多替换（进入编码域）的原始指令数（非 `icmp eq/ne`）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub max_replaced_insts: usize,
    /// 参与编码的最小整数位宽（`2..=64`，越界截断）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub min_bitwidth: usize,
    /// 候选指令进入编码域的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub encode_pct: u8,
    /// 生成新密钥而非继承操作数密钥的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub rekey_pct: u8,
}

impl Default for AffineEncodingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 55,
            skip_total_insts: 20000,
            max_replaced_insts: 4096,
            min_bitwidth: 8,
            encode_pct: 90,
            rekey_pct: 75,
        }
    }
}

impl AffineEncodingConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }

        self.other_pct = clamp_pct("[affine_encoding]", "other_pct", self.other_pct);
        self.encode_pct = clamp_pct("[affine_encoding]", "encode_pct", self.encode_pct);
        self.rekey_pct = clamp_pct("[affine_encoding]", "rekey_pct", self.rekey_pct);

        if self.max_replaced_insts == 0 {
            pwarn!(
                TAG,
                "[affine_encoding] max_replaced_insts = 0 无意义，已修正为 1。"
            );
            self.max_replaced_insts = 1;
        }
        if self.min_bitwidth < 2 {
            pwarn!(
                TAG,
                "[affine_encoding] min_bitwidth = {} 过小，已修正为 2。",
                self.min_bitwidth
            );
            self.min_bitwidth = 2;
        } else if self.min_bitwidth > 64 {
            pwarn!(
                TAG,
                "[affine_encoding] min_bitwidth = {} 超出上限 64，已截断为 64。",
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
        let mut cfg = AffineEncodingConfig {
            other_pct: 150,
            encode_pct: 120,
            rekey_pct: 101,
            skip_total_insts: 0,
            max_replaced_insts: 0,
            min_bitwidth: 1,
            ..Default::default()
        };
        cfg.finalize();
        assert_eq!(cfg.other_pct, 100);
        assert_eq!(cfg.encode_pct, 100);
        assert_eq!(cfg.rekey_pct, 100);
        assert_eq!(cfg.skip_total_insts, 0);
        assert_eq!(cfg.max_replaced_insts, 1);
        assert_eq!(cfg.min_bitwidth, 2);
    }

    #[test]
    fn finalize_clamps_min_bitwidth_upper_bound() {
        let mut cfg = AffineEncodingConfig {
            min_bitwidth: 128,
            ..Default::default()
        };
        cfg.finalize();
        assert_eq!(cfg.min_bitwidth, 64);

        let mut rule = AffineEncodingRuleConfig {
            min_bitwidth: Some(128),
            ..Default::default()
        };
        rule.finalize(0);
        assert_eq!(rule.min_bitwidth, Some(64));
    }

    #[test]
    fn rule_resolve_overlays_only_set_fields() {
        let base = AffineEncodingConfig::default();
        let rule = AffineEncodingRuleConfig {
            skip_total_insts: Some(64),
            encode_pct: Some(100),
            rekey_pct: Some(0),
            min_bitwidth: Some(16),
            max_replaced_insts: Some(9),
        };
        let resolved = rule.resolve(&base);
        assert_eq!(resolved.skip_total_insts, 64);
        assert_eq!(resolved.encode_pct, 100);
        assert_eq!(resolved.rekey_pct, 0);
        assert_eq!(resolved.min_bitwidth, 16);
        assert_eq!(resolved.max_replaced_insts, 9);
        assert_eq!(resolved.other_pct, base.other_pct);
    }

    #[test]
    fn rejects_unknown_fields() {
        for raw in [
            "unknown_field = 1",
            "max_total_insts = 20000",
            "max_rewrites = 10",
        ] {
            assert!(toml::from_str::<AffineEncodingConfig>(raw).is_err());
            assert!(toml::from_str::<AffineEncodingRuleConfig>(raw).is_err());
        }
    }
}
