// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/control_flow_flattening.rs

//! `[control_flow_flattening]` 配置段：PRNG 控制流平坦化强度、块数上限与
//! PRNG 调度器；选函数复用 [`super::target_func::TargetFuncConfig`]，
//! 未命中规则时由 `other_pct` 决定。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

/// 全局 `skip_total_blocks` 的宽容反序列化：`0` 表示无上限，负值告警后按 `0` 处理。
///
/// 只用于全局 `usize` 字段。规则级是 `Option<usize>`，负值必须回退为 `None`（继承全局），
/// 不能走这条路径：`Some(0)` 会拆掉全局 4096 安全阀。
fn limit_from_i64(field: &str, value: i64) -> Result<usize, String> {
    if value < 0 {
        pwarn!(TAG, "{} = {} 为负数，按 0（无上限）处理。", field, value);
        return Ok(0);
    }
    usize::try_from(value).map_err(|_| format!("{field} = {value} 超出当前平台 usize 范围"))
}

fn de_limit<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    use serde::de::Error as _;
    limit_from_i64("skip_total_blocks", i64::deserialize(deserializer)?).map_err(D::Error::custom)
}

/// 控制流平坦化使用的 PRNG 调度器（对应 `lib-unknown-rand` 生成器族）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CffDispatch {
    SplitMix64,
    #[default]
    Xoshiro,
    Cwg,
}

/// `target_func` 规则中 `control_flow_flattening` 的专有覆盖配置。
///
/// 未设置的字段回退到全局 `[control_flow_flattening]` 配置；`enabled` 与
/// `other_pct` 只属于全局 Pass 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControlFlowFlatteningRuleConfig {
    /// 规则覆盖的函数基本块数跳过阈值（删除不可达块后）；`0` 表示无上限。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub skip_total_blocks: Option<usize>,
    /// 规则覆盖的单函数原生 switch case 数上限；`0` 表示禁止含 switch 的函数。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_native_switch_cases: Option<usize>,
    /// 规则覆盖的函数内原生 switch case 总数上限；`0` 表示无上限。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_total_switch_cases: Option<usize>,
    /// 规则覆盖的 SSA 栈降级最大迭代次数；有效下限为 2。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_fix_stack_iters: Option<usize>,
    /// 规则覆盖的诱饵 case 数量占基本块数百分比（0..=100）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub decoy_cases_pct: Option<u8>,
    /// 规则覆盖的 PRNG 调度器族。
    pub dispatch: Option<CffDispatch>,
}

impl ControlFlowFlatteningRuleConfig {
    /// 将规则覆盖字段叠加到全局配置上，生成单个函数的有效配置。
    pub fn resolve(&self, base: &ControlFlowFlatteningConfig) -> ControlFlowFlatteningConfig {
        let mut cfg = base.clone();
        if let Some(v) = self.skip_total_blocks {
            cfg.skip_total_blocks = v;
        }
        if let Some(v) = self.max_native_switch_cases {
            cfg.max_native_switch_cases = v;
        }
        if let Some(v) = self.max_total_switch_cases {
            cfg.max_total_switch_cases = v;
        }
        if let Some(v) = self.max_fix_stack_iters {
            cfg.max_fix_stack_iters = v;
        }
        if let Some(v) = self.decoy_cases_pct {
            cfg.decoy_cases_pct = v;
        }
        if let Some(v) = self.dispatch {
            cfg.dispatch = v;
        }
        cfg
    }

    pub(super) fn finalize(&mut self, rule_index: usize) {
        let context = format!("[[target_func.rules]] #{rule_index} passes.control_flow_flattening");

        if let Some(v) = self.max_fix_stack_iters
            && v < 2
        {
            pwarn!(
                TAG,
                "{} max_fix_stack_iters = {} 小于 2（跨块 PHI 结果需两轮降级），已修正为 2。",
                context,
                v
            );
            self.max_fix_stack_iters = Some(2);
        }
        if let Some(v) = self.decoy_cases_pct
            && v > 100
        {
            pwarn!(
                TAG,
                "{} decoy_cases_pct = {} 超出上限 100，已截断为 100。",
                context,
                v
            );
            self.decoy_cases_pct = Some(100);
        }
    }
}

/// `[control_flow_flattening]` 顶层配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControlFlowFlatteningConfig {
    /// 是否启用该 Pass（关闭时输出跳过日志并返回）。
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与平坦化的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_pct: u8,
    /// 函数删除不可达块后的原始基本块数超过该值时整函数跳过（安全阀）；0 表示无上限。
    #[serde(deserialize_with = "de_limit")]
    pub skip_total_blocks: usize,
    /// 原生 switch 的 case 数超过该值时整函数跳过；0 表示不允许含 switch 的函数。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub max_native_switch_cases: usize,
    /// 函数内全部原生 switch 的 case 总数上限（逐 case 线性展开的总预算）；0 表示无上限。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub max_total_switch_cases: usize,
    /// fixStack 降级 SSA 的最大迭代次数；有效下限为 2（0/1 归一为 2）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub max_fix_stack_iters: usize,
    /// 诱饵 case 数量占删除不可达块后的基本块数的百分比 (0..=100)；0 表示不生成诱饵。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub decoy_cases_pct: u8,
    /// 直接指定使用的 PRNG 调度器。
    pub dispatch: CffDispatch,
}

impl Default for ControlFlowFlatteningConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 65,
            skip_total_blocks: 4096,
            max_native_switch_cases: 2048,
            max_total_switch_cases: 4096,
            max_fix_stack_iters: 1024,
            decoy_cases_pct: 25,
            dispatch: CffDispatch::Xoshiro,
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
        if self.max_fix_stack_iters < 2 {
            pwarn!(
                TAG,
                "[control_flow_flattening] max_fix_stack_iters = {} 小于 2（跨块 PHI 结果需两轮降级），已修正为 2。",
                self.max_fix_stack_iters
            );
            self.max_fix_stack_iters = 2;
        }
        if self.decoy_cases_pct > 100 {
            pwarn!(
                TAG,
                "[control_flow_flattening] decoy_cases_pct = {} 超出上限 100，已截断为 100。",
                self.decoy_cases_pct
            );
            self.decoy_cases_pct = 100;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::conf::OllvmConfig;

    #[test]
    fn finalize_clamps_invalid_values() {
        let mut cfg = ControlFlowFlatteningConfig {
            other_pct: 200,
            max_fix_stack_iters: 0,
            decoy_cases_pct: 150,
            ..Default::default()
        };
        cfg.finalize();
        assert_eq!(cfg.other_pct, 100);
        assert_eq!(cfg.max_fix_stack_iters, 2);
        assert_eq!(cfg.decoy_cases_pct, 100);

        let mut one_iter = ControlFlowFlatteningConfig {
            max_fix_stack_iters: 1,
            ..Default::default()
        };
        one_iter.finalize();
        assert_eq!(one_iter.max_fix_stack_iters, 2);
    }

    #[test]
    fn skip_total_blocks_zero_means_unlimited_and_negative_warns_to_zero() {
        let zero: OllvmConfig =
            toml::from_str("[control_flow_flattening]\nskip_total_blocks = 0\n")
                .expect("0 应可解析");
        assert_eq!(zero.control_flow_flattening.skip_total_blocks, 0);

        let negative: OllvmConfig =
            toml::from_str("[control_flow_flattening]\nskip_total_blocks = -7\n")
                .expect("负值应宽容解析");
        assert_eq!(negative.control_flow_flattening.skip_total_blocks, 0);

        let rule: OllvmConfig = toml::from_str(
            "[[target_func.rules]]\nfunc = \"x\"\npasses = { control_flow_flattening = { skip_total_blocks = -1 } }\n",
        )
        .expect("规则负值应宽容解析");
        let rule = rule.target_func.rules[0]
            .passes
            .get("control_flow_flattening")
            .and_then(|r| r.as_control_flow_flattening())
            .expect("存在 control_flow_flattening 规则");
        assert_eq!(rule.skip_total_blocks, None);
        let resolved = rule.resolve(&ControlFlowFlatteningConfig::default());
        assert_eq!(resolved.skip_total_blocks, 4096);
    }

    #[test]
    fn target_func_rule_override_parses_and_resolves() {
        let cfg: OllvmConfig = toml::from_str(
            r#"
            [[target_func.rules]]
            func = "flatten_me"
            passes = { control_flow_flattening = {
                skip_total_blocks = 42,
                max_native_switch_cases = 16,
                max_fix_stack_iters = 8,
                decoy_cases_pct = 50,
                dispatch = "cwg",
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
        assert_eq!(resolved.skip_total_blocks, 42);
        assert_eq!(resolved.max_native_switch_cases, 16);
        assert_eq!(resolved.max_fix_stack_iters, 8);
        assert_eq!(resolved.decoy_cases_pct, 50);
        assert_eq!(resolved.dispatch, CffDispatch::Cwg);
        assert_eq!(resolved.other_pct, base.other_pct);
    }

    #[test]
    fn rule_finalize_clamps_invalid_values() {
        let mut cfg: OllvmConfig = toml::from_str(
            r#"
            [[target_func.rules]]
            func = "clamp"
            passes = { control_flow_flattening = {
                skip_total_blocks = 0,
                max_native_switch_cases = 0,
                max_fix_stack_iters = 0,
                decoy_cases_pct = 200,
                dispatch = "splitmix64",
            } }
            "#,
        )
        .expect("control_flow_flattening 规则应可解析");
        let mut base = ControlFlowFlatteningConfig::default();
        base.finalize();
        cfg.target_func.finalize(&base);
        let rule = cfg.target_func.rules[0]
            .passes
            .get("control_flow_flattening")
            .and_then(|r| r.as_control_flow_flattening())
            .expect("存在 control_flow_flattening 规则");
        assert_eq!(rule.skip_total_blocks, Some(0));
        assert_eq!(rule.max_native_switch_cases, Some(0));
        assert_eq!(rule.max_fix_stack_iters, Some(2));
        assert_eq!(rule.decoy_cases_pct, Some(100));
        assert_eq!(rule.dispatch, Some(CffDispatch::SplitMix64));
    }

    #[test]
    fn legacy_and_removed_fields_are_rejected() {
        for raw in [
            "[control_flow_flattening]\nmax_flatten_blocks = 100\n",
            "[control_flow_flattening]\ndecoy_cases = 3\n",
            "[control_flow_flattening]\nsplitmix64_weight = 100\n",
            "[control_flow_flattening]\nxoshiro_weight = 100\n",
            "[control_flow_flattening]\ncwg_weight = 100\n",
            "[control_flow_flattening]\ndispatch = \"unknown\"\n",
            "[[target_func.rules]]\nfunc = \"x\"\npasses = { control_flow_flattening = { max_flatten_blocks = 10 } }\n",
            "[[target_func.rules]]\nfunc = \"x\"\npasses = { control_flow_flattening = { decoy_cases = 2 } }\n",
            "[[target_func.rules]]\nfunc = \"x\"\npasses = { control_flow_flattening = { xoshiro_weight = 100 } }\n",
        ] {
            assert!(
                toml::from_str::<OllvmConfig>(raw).is_err(),
                "应拒绝旧字段:\n{raw}"
            );
        }
    }
}
