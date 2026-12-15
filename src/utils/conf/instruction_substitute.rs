// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/instruction_substitute.rs

//! `[instruction_substitute]` 配置段：MBA 指令替换与常量分裂；函数选择复用
//! [`super::target_func::TargetFuncConfig`]，未命中规则时由 `other_pct` 决定。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

/// `target_func` 规则中 `instruction_substitute` 的专有覆盖配置。
///
/// 未设置的字段回退到全局 `[instruction_substitute]` 配置；`enabled` 与
/// `other_pct` 只属于全局 Pass 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InstructionSubstituteRuleConfig {
    pub max_total_insts: Option<usize>,
    pub inst_pct: Option<u8>,
    pub const_pct: Option<u8>,
    pub min_bitwidth: Option<usize>,
    pub add_xorand_weight: Option<u32>,
    pub add_orand_weight: Option<u32>,
    pub sub_xorandnot_weight: Option<u32>,
    pub sub_vianeg_weight: Option<u32>,
    pub xor_orsuband_weight: Option<u32>,
    pub xor_addsuband_weight: Option<u32>,
    pub and_orsubxor_weight: Option<u32>,
    pub and_demorgan_weight: Option<u32>,
    pub or_andaddxor_weight: Option<u32>,
    pub or_demorgan_weight: Option<u32>,
}

impl InstructionSubstituteRuleConfig {
    /// 将规则覆盖字段叠加到全局配置上，生成单个函数的有效配置。
    pub fn resolve(&self, base: &InstructionSubstituteConfig) -> InstructionSubstituteConfig {
        let mut cfg = base.clone();
        if let Some(v) = self.max_total_insts {
            cfg.max_total_insts = v;
        }
        if let Some(v) = self.inst_pct {
            cfg.inst_pct = v;
        }
        if let Some(v) = self.const_pct {
            cfg.const_pct = v;
        }
        if let Some(v) = self.min_bitwidth {
            cfg.min_bitwidth = v;
        }
        if let Some(v) = self.add_xorand_weight {
            cfg.add_xorand_weight = v;
        }
        if let Some(v) = self.add_orand_weight {
            cfg.add_orand_weight = v;
        }
        if let Some(v) = self.sub_xorandnot_weight {
            cfg.sub_xorandnot_weight = v;
        }
        if let Some(v) = self.sub_vianeg_weight {
            cfg.sub_vianeg_weight = v;
        }
        if let Some(v) = self.xor_orsuband_weight {
            cfg.xor_orsuband_weight = v;
        }
        if let Some(v) = self.xor_addsuband_weight {
            cfg.xor_addsuband_weight = v;
        }
        if let Some(v) = self.and_orsubxor_weight {
            cfg.and_orsubxor_weight = v;
        }
        if let Some(v) = self.and_demorgan_weight {
            cfg.and_demorgan_weight = v;
        }
        if let Some(v) = self.or_andaddxor_weight {
            cfg.or_andaddxor_weight = v;
        }
        if let Some(v) = self.or_demorgan_weight {
            cfg.or_demorgan_weight = v;
        }
        cfg
    }

    pub(super) fn finalize(&mut self, rule_index: usize) {
        let context = format!("[[target_func.rules]] #{rule_index} passes.instruction_substitute");

        if let Some(v) = self.max_total_insts
            && v == 0
        {
            pwarn!(TAG, "{} max_total_insts = 0 无意义，已修正为 1。", context);
            self.max_total_insts = Some(1);
        }
        if let Some(v) = self.inst_pct {
            self.inst_pct = Some(clamp_pct(&context, "inst_pct", v));
        }
        if let Some(v) = self.const_pct {
            self.const_pct = Some(clamp_pct(&context, "const_pct", v));
        }
        if let Some(v) = self.min_bitwidth
            && v < 2
        {
            pwarn!(TAG, "{} min_bitwidth = {} 过小，已修正为 2。", context, v);
            self.min_bitwidth = Some(2);
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct InstructionSubstituteConfig {
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与替换的概率 (0..=100)。
    pub other_pct: u8,
    /// 单函数初始指令总数上限，超过则整函数跳过。
    pub max_total_insts: usize,
    /// 候选二元/比较指令被替换的概率 (0..=100)。
    pub inst_pct: u8,
    /// 候选常量操作数被分裂的概率 (0..=100)。
    pub const_pct: u8,
    /// 参与替换的最小整数位宽（下限 2）。
    pub min_bitwidth: usize,
    pub add_xorand_weight: u32,
    pub add_orand_weight: u32,
    pub sub_xorandnot_weight: u32,
    pub sub_vianeg_weight: u32,
    pub xor_orsuband_weight: u32,
    pub xor_addsuband_weight: u32,
    pub and_orsubxor_weight: u32,
    pub and_demorgan_weight: u32,
    pub or_andaddxor_weight: u32,
    pub or_demorgan_weight: u32,
}

impl Default for InstructionSubstituteConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 32,
            max_total_insts: 20000,
            inst_pct: 60,
            const_pct: 35,
            min_bitwidth: 8,
            add_xorand_weight: 50,
            add_orand_weight: 50,
            sub_xorandnot_weight: 50,
            sub_vianeg_weight: 40,
            xor_orsuband_weight: 50,
            xor_addsuband_weight: 50,
            and_orsubxor_weight: 50,
            and_demorgan_weight: 50,
            or_andaddxor_weight: 50,
            or_demorgan_weight: 50,
        }
    }
}

impl InstructionSubstituteConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }

        self.other_pct = clamp_pct("[instruction_substitute]", "other_pct", self.other_pct);
        self.inst_pct = clamp_pct("[instruction_substitute]", "inst_pct", self.inst_pct);
        self.const_pct = clamp_pct("[instruction_substitute]", "const_pct", self.const_pct);

        if self.max_total_insts == 0 {
            pwarn!(
                TAG,
                "[instruction_substitute] max_total_insts = 0 无意义，已修正为 1。"
            );
            self.max_total_insts = 1;
        }
        if self.min_bitwidth < 2 {
            pwarn!(
                TAG,
                "[instruction_substitute] min_bitwidth = {} 过小，已修正为 2。",
                self.min_bitwidth
            );
            self.min_bitwidth = 2;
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
    fn defaults_match_source_pass_parameters() {
        let cfg = InstructionSubstituteConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.other_pct, 32);
        assert_eq!(cfg.max_total_insts, 20000);
        assert_eq!(cfg.inst_pct, 60);
        assert_eq!(cfg.const_pct, 35);
        assert_eq!(cfg.min_bitwidth, 8);
        assert_eq!(cfg.add_xorand_weight, 50);
        assert_eq!(cfg.add_orand_weight, 50);
        assert_eq!(cfg.sub_xorandnot_weight, 50);
        assert_eq!(cfg.sub_vianeg_weight, 40);
        assert_eq!(cfg.xor_orsuband_weight, 50);
        assert_eq!(cfg.xor_addsuband_weight, 50);
        assert_eq!(cfg.and_orsubxor_weight, 50);
        assert_eq!(cfg.and_demorgan_weight, 50);
        assert_eq!(cfg.or_andaddxor_weight, 50);
        assert_eq!(cfg.or_demorgan_weight, 50);
    }

    #[test]
    fn finalize_clamps_percentages_and_limits() {
        let mut cfg = InstructionSubstituteConfig {
            other_pct: 150,
            inst_pct: 120,
            const_pct: 99,
            max_total_insts: 0,
            min_bitwidth: 1,
            ..Default::default()
        };
        cfg.finalize();
        assert_eq!(cfg.other_pct, 100);
        assert_eq!(cfg.inst_pct, 100);
        assert_eq!(cfg.const_pct, 99);
        assert_eq!(cfg.max_total_insts, 1);
        assert_eq!(cfg.min_bitwidth, 2);
    }

    #[test]
    fn rule_resolve_overlays_only_set_fields() {
        let base = InstructionSubstituteConfig::default();
        let rule = InstructionSubstituteRuleConfig {
            inst_pct: Some(100),
            const_pct: Some(0),
            sub_vianeg_weight: Some(7),
            ..Default::default()
        };
        let resolved = rule.resolve(&base);
        assert_eq!(resolved.inst_pct, 100);
        assert_eq!(resolved.const_pct, 0);
        assert_eq!(resolved.sub_vianeg_weight, 7);
        assert_eq!(resolved.other_pct, base.other_pct);
        assert_eq!(resolved.add_xorand_weight, base.add_xorand_weight);
    }
}
