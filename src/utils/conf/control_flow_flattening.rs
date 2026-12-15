// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/control_flow_flattening.rs

//! `[control_flow_flattening]` 配置段：PRNG 控制流平坦化强度、块数预算与
//! 生成器权重；选函数复用 [`super::target_func::TargetFuncConfig`]，
//! 未命中规则时由 `other_pct` 决定。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

const MAX_DECOY_CASES: usize = 64;
const MAX_WEIGHT: u32 = 100;

/// `target_func` 规则中 `control_flow_flattening` 的专有覆盖配置。
///
/// 未设置的字段回退到全局 `[control_flow_flattening]` 配置；`enabled` 与
/// `other_pct` 只属于全局 Pass 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControlFlowFlatteningRuleConfig {
    pub max_flatten_blocks: Option<usize>,
    pub max_native_switch_cases: Option<usize>,
    pub max_fix_stack_iters: Option<usize>,
    pub decoy_cases: Option<usize>,
    pub splitmix64_weight: Option<u32>,
    pub xoshiro_weight: Option<u32>,
    pub cwg_weight: Option<u32>,
}

impl ControlFlowFlatteningRuleConfig {
    /// 将规则覆盖字段叠加到全局配置上，生成单个函数的有效配置。
    pub fn resolve(&self, base: &ControlFlowFlatteningConfig) -> ControlFlowFlatteningConfig {
        let mut cfg = base.clone();
        if let Some(v) = self.max_flatten_blocks {
            cfg.max_flatten_blocks = v;
        }
        if let Some(v) = self.max_native_switch_cases {
            cfg.max_native_switch_cases = v;
        }
        if let Some(v) = self.max_fix_stack_iters {
            cfg.max_fix_stack_iters = v;
        }
        if let Some(v) = self.decoy_cases {
            cfg.decoy_cases = v;
        }
        if let Some(v) = self.splitmix64_weight {
            cfg.splitmix64_weight = v;
        }
        if let Some(v) = self.xoshiro_weight {
            cfg.xoshiro_weight = v;
        }
        if let Some(v) = self.cwg_weight {
            cfg.cwg_weight = v;
        }
        cfg
    }

    pub(super) fn finalize(&mut self, rule_index: usize) {
        let context = format!("[[target_func.rules]] #{rule_index} passes.control_flow_flattening");

        if let Some(v) = self.max_flatten_blocks
            && v == 0
        {
            pwarn!(
                TAG,
                "{} max_flatten_blocks = 0 无意义，已修正为 1。",
                context
            );
            self.max_flatten_blocks = Some(1);
        }
        if let Some(v) = self.max_fix_stack_iters
            && v == 0
        {
            pwarn!(
                TAG,
                "{} max_fix_stack_iters = 0 无意义，已修正为 1。",
                context
            );
            self.max_fix_stack_iters = Some(1);
        }
        if let Some(v) = self.decoy_cases
            && v > MAX_DECOY_CASES
        {
            pwarn!(
                TAG,
                "{} decoy_cases = {} 超出上限 {}，已截断。",
                context,
                v,
                MAX_DECOY_CASES
            );
            self.decoy_cases = Some(MAX_DECOY_CASES);
        }
        for (name, slot) in [
            ("splitmix64_weight", &mut self.splitmix64_weight),
            ("xoshiro_weight", &mut self.xoshiro_weight),
            ("cwg_weight", &mut self.cwg_weight),
        ] {
            if let Some(v) = *slot
                && v > MAX_WEIGHT
            {
                pwarn!(
                    TAG,
                    "{} {} = {} 超出上限 {}，已截断。",
                    context,
                    name,
                    v,
                    MAX_WEIGHT
                );
                *slot = Some(MAX_WEIGHT);
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ControlFlowFlatteningConfig {
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与平坦化的概率 (0..=100)。
    pub other_pct: u8,
    /// 函数基本块数超过该值时整函数跳过。
    pub max_flatten_blocks: usize,
    /// 原生 switch 的 case 数超过该值时整函数跳过；0 表示不允许含 switch 的函数。
    pub max_native_switch_cases: usize,
    /// fixStack 降级 SSA 的最大迭代次数。
    pub max_fix_stack_iters: usize,
    /// 诱饵 case 基础数量；PRNG 编码器还会额外叠加 0~3 个随机诱饵。
    pub decoy_cases: usize,
    pub splitmix64_weight: u32,
    pub xoshiro_weight: u32,
    pub cwg_weight: u32,
}

impl Default for ControlFlowFlatteningConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 65,
            max_flatten_blocks: 100,
            max_native_switch_cases: 512,
            max_fix_stack_iters: 100,
            decoy_cases: 3,
            splitmix64_weight: 60,
            xoshiro_weight: 75,
            cwg_weight: 50,
        }
    }
}

impl ControlFlowFlatteningConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }
        if self.other_pct > 100 {
            pwarn!(
                TAG,
                "[control_flow_flattening] other_pct = {} 超出上限 100，已截断为 100。",
                self.other_pct
            );
            self.other_pct = 100;
        }
        if self.max_flatten_blocks == 0 {
            pwarn!(
                TAG,
                "[control_flow_flattening] max_flatten_blocks = 0 无意义，已修正为 1。"
            );
            self.max_flatten_blocks = 1;
        }
        if self.max_fix_stack_iters == 0 {
            pwarn!(
                TAG,
                "[control_flow_flattening] max_fix_stack_iters = 0 无意义，已修正为 1。"
            );
            self.max_fix_stack_iters = 1;
        }
        if self.decoy_cases > MAX_DECOY_CASES {
            pwarn!(
                TAG,
                "[control_flow_flattening] decoy_cases = {} 超出上限 {}，已截断。",
                self.decoy_cases,
                MAX_DECOY_CASES
            );
            self.decoy_cases = MAX_DECOY_CASES;
        }
        for (name, slot) in [
            ("splitmix64_weight", &mut self.splitmix64_weight),
            ("xoshiro_weight", &mut self.xoshiro_weight),
            ("cwg_weight", &mut self.cwg_weight),
        ] {
            if *slot > MAX_WEIGHT {
                pwarn!(
                    TAG,
                    "[control_flow_flattening] {} = {} 超出上限 {}，已截断。",
                    name,
                    *slot,
                    MAX_WEIGHT
                );
                *slot = MAX_WEIGHT;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::conf::OllvmConfig;

    #[test]
    fn default_values_match_legacy_env_defaults() {
        let cfg = ControlFlowFlatteningConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.other_pct, 65);
        assert_eq!(cfg.max_flatten_blocks, 100);
        assert_eq!(cfg.max_native_switch_cases, 512);
        assert_eq!(cfg.max_fix_stack_iters, 100);
        assert_eq!(cfg.decoy_cases, 3);
        assert_eq!(cfg.splitmix64_weight, 60);
        assert_eq!(cfg.xoshiro_weight, 75);
        assert_eq!(cfg.cwg_weight, 50);
    }

    #[test]
    fn finalize_clamps_invalid_values() {
        let mut cfg = ControlFlowFlatteningConfig {
            other_pct: 200,
            max_flatten_blocks: 0,
            max_fix_stack_iters: 0,
            decoy_cases: 999,
            splitmix64_weight: 101,
            xoshiro_weight: 500,
            cwg_weight: 1000,
            ..Default::default()
        };
        cfg.finalize();
        assert_eq!(cfg.other_pct, 100);
        assert_eq!(cfg.max_flatten_blocks, 1);
        assert_eq!(cfg.max_fix_stack_iters, 1);
        assert_eq!(cfg.decoy_cases, MAX_DECOY_CASES);
        assert_eq!(cfg.splitmix64_weight, 100);
        assert_eq!(cfg.xoshiro_weight, 100);
        assert_eq!(cfg.cwg_weight, 100);
    }

    #[test]
    fn target_func_rule_override_parses_and_resolves() {
        let cfg: OllvmConfig = toml::from_str(
            r#"
            [[target_func.rules]]
            func = "flatten_me"
            passes = { control_flow_flattening = {
                max_flatten_blocks = 42,
                decoy_cases = 5,
                xoshiro_weight = 100,
                splitmix64_weight = 0,
                cwg_weight = 0,
            } }
            "#,
        )
        .expect("control_flow_flattening 规则应可解析");
        let rule = cfg.target_func.rules[0]
            .passes
            .get("control_flow_flattening")
            .and_then(|r| r.as_control_flow_flattening())
            .expect("存在 control_flow_flattening 规则");
        let base = ControlFlowFlatteningConfig::default();
        let resolved = rule.resolve(&base);
        assert_eq!(resolved.max_flatten_blocks, 42);
        assert_eq!(resolved.decoy_cases, 5);
        assert_eq!(resolved.xoshiro_weight, 100);
        assert_eq!(resolved.splitmix64_weight, 0);
        assert_eq!(resolved.cwg_weight, 0);
        assert_eq!(resolved.other_pct, base.other_pct);
    }
}
