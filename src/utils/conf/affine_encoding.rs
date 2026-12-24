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
    /// 规则覆盖的函数原始指令数跳过阈值；`0` 表示跳过所有非空函数。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub skip_total_insts: Option<usize>,
    /// 规则覆盖的单函数最多替换（进入编码域）原始指令数；`0` 修正为 `1`。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_replaced_insts: Option<usize>,
    /// 规则覆盖的候选指令进入编码域概率（0..=100）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub encode_pct: Option<u8>,
    /// 规则覆盖的生成新密钥概率（0..=100）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub rekey_pct: Option<u8>,
    /// 规则覆盖的 poison refinement 开关（同全局字段语义）。
    pub poison_refinement_enabled: Option<bool>,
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
        if let Some(v) = self.encode_pct {
            cfg.encode_pct = v;
        }
        if let Some(v) = self.rekey_pct {
            cfg.rekey_pct = v;
        }
        if let Some(v) = self.poison_refinement_enabled {
            cfg.poison_refinement_enabled = v;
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
    /// 是否启用该 Pass（关闭时输出跳过日志并返回）。
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与编码的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_pct: u8,
    /// 函数原始指令总数超过该值时整函数跳过（安全阀）；`0` 表示跳过所有非空函数。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub skip_total_insts: usize,
    /// 单函数最多替换（进入编码域）的原始指令数（非 `icmp eq/ne`）；`0` 在 `finalize()` 中
    /// 修正为 `1`，达到上限后其余指令按边界解码处理（`icmp eq/ne` 仍可改写）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub max_replaced_insts: usize,
    /// 候选指令进入编码域的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub encode_pct: u8,
    /// 生成新密钥而非继承操作数密钥的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub rekey_pct: u8,
    /// 是否允许合法的 poison refinement：丢弃 `nsw`/`nuw` 改写带标志指令，
    /// 并允许 `samesign` 的 `icmp eq/ne`（改写时清除 `samesign`）。
    pub poison_refinement_enabled: bool,
}

impl Default for AffineEncodingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 55,
            skip_total_insts: 20000,
            max_replaced_insts: 4096,
            encode_pct: 90,
            rekey_pct: 75,
            poison_refinement_enabled: false,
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
            ..Default::default()
        };
        cfg.finalize();
        assert_eq!(cfg.other_pct, 100);
        assert_eq!(cfg.encode_pct, 100);
        assert_eq!(cfg.rekey_pct, 100);
        assert_eq!(cfg.skip_total_insts, 0);
        assert_eq!(cfg.max_replaced_insts, 1);
    }

    #[test]
    fn rule_resolve_overlays_only_set_fields() {
        let base = AffineEncodingConfig::default();
        let rule = AffineEncodingRuleConfig {
            skip_total_insts: Some(64),
            encode_pct: Some(100),
            rekey_pct: Some(0),
            max_replaced_insts: Some(9),
            poison_refinement_enabled: Some(true),
        };
        let resolved = rule.resolve(&base);
        assert_eq!(resolved.skip_total_insts, 64);
        assert_eq!(resolved.encode_pct, 100);
        assert_eq!(resolved.rekey_pct, 0);
        assert_eq!(resolved.max_replaced_insts, 9);
        assert!(resolved.poison_refinement_enabled);
        assert_eq!(resolved.other_pct, base.other_pct);
        assert!(!base.poison_refinement_enabled);
    }

    #[test]
    fn rejects_unknown_fields() {
        for raw in [
            "unknown_field = 1",
            "max_total_insts = 20000",
            "max_rewrites = 10",
            "min_bitwidth = 8",
        ] {
            assert!(toml::from_str::<AffineEncodingConfig>(raw).is_err());
            assert!(toml::from_str::<AffineEncodingRuleConfig>(raw).is_err());
        }
    }
}
