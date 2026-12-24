// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/control_flow_entanglement.rs

//! `[control_flow_entanglement]` 配置段：为无条件 `br`、条件分支、`switch` 目标与
//! `invoke` 正常后继生成不透明谓词守卫，并支持无条件 `br` 的运行期语义双胞胎分支；
//! 选函数复用 [`super::target_func::TargetFuncConfig`]，未命中规则时由 `other_pct` 决定。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

/// 函数原始基本块数超过该值时整函数跳过的默认安全阈值。
pub(crate) const SKIP_TOTAL_BLOCKS: usize = 4096;

/// 内部固定假块拓扑（rich 档）：未命中真实块假边时，每条受守卫边生成的克隆垃圾块数量范围。
pub(crate) const BOGUS_MIN_BLOCKS: usize = 1;
pub(crate) const BOGUS_MAX_BLOCKS: usize = 3;
/// 假块簇追加额外真实出口的概率 (%)。
pub(crate) const FAKE_MULTI_EXIT_PCT: u8 = 60;
/// 假块簇生成假回边的概率 (%)。
pub(crate) const FAKE_BACKEDGE_PCT: u8 = 30;
/// 假块随机打散插入函数布局。
pub(crate) const SCATTER_LAYOUT: bool = true;

/// 不透明谓词强度层级（对应 `lib-unknown-opaque` 的 fast/medium/heavy 三层）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PredLevel {
    #[default]
    Fast,
    Medium,
    Heavy,
    /// fast:medium:heavy = 4:2:1 加权随机。
    Mixed,
}

/// `target_func` 规则中 `control_flow_entanglement` 的专有覆盖配置。
///
/// 未设置的字段回退到全局 `[control_flow_entanglement]` 配置；`enabled` 与
/// `other_pct` 只属于全局 Pass 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControlFlowEntanglementRuleConfig {
    /// 规则覆盖的函数原始基本块数跳过阈值；`0` 表示无上限。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub skip_total_blocks: Option<usize>,
    /// 规则覆盖的单函数新增块预算上限；`0` 表示不处理站点。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_added_blocks: Option<usize>,
    /// 规则覆盖的无条件 `br` 普通谓词守卫概率（0..=100）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub uncond_pct: Option<u8>,
    /// 规则覆盖的不透明谓词强度层级。
    pub pred_level: Option<PredLevel>,
    /// 规则覆盖的真实块假边概率（0..=100）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub real_block_pct: Option<u8>,
    /// 规则覆盖的条件分支纠缠概率（0..=100）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub cond_br_pct: Option<u8>,
    /// 规则覆盖的 switch 目标 trampoline 纠缠概率（0..=100）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub switch_pct: Option<u8>,
    /// 规则覆盖的 invoke 正常后继纠缠概率（0..=100）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub invoke_pct: Option<u8>,
    /// 规则覆盖的语义双胞胎分支概率（0..=100）。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub twin_pct: Option<u8>,
}

impl ControlFlowEntanglementRuleConfig {
    /// 将规则覆盖字段叠加到全局配置上，生成单个函数的有效配置。
    pub fn resolve(&self, base: &ControlFlowEntanglementConfig) -> ControlFlowEntanglementConfig {
        let mut cfg = base.clone();
        if let Some(v) = self.skip_total_blocks {
            cfg.skip_total_blocks = v;
        }
        if let Some(v) = self.max_added_blocks {
            cfg.max_added_blocks = v;
        }
        if let Some(v) = self.uncond_pct {
            cfg.uncond_pct = v;
        }
        if let Some(v) = self.pred_level {
            cfg.pred_level = v;
        }
        if let Some(v) = self.real_block_pct {
            cfg.real_block_pct = v;
        }
        if let Some(v) = self.cond_br_pct {
            cfg.cond_br_pct = v;
        }
        if let Some(v) = self.switch_pct {
            cfg.switch_pct = v;
        }
        if let Some(v) = self.invoke_pct {
            cfg.invoke_pct = v;
        }
        if let Some(v) = self.twin_pct {
            cfg.twin_pct = v;
        }
        cfg
    }

    pub(super) fn finalize(&mut self, rule_index: usize) {
        let context =
            format!("[[target_func.rules]] #{rule_index} passes.control_flow_entanglement");
        for (name, slot) in [
            ("uncond_pct", &mut self.uncond_pct),
            ("real_block_pct", &mut self.real_block_pct),
            ("cond_br_pct", &mut self.cond_br_pct),
            ("switch_pct", &mut self.switch_pct),
            ("invoke_pct", &mut self.invoke_pct),
            ("twin_pct", &mut self.twin_pct),
        ] {
            if let Some(v) = *slot
                && v > 100
            {
                pwarn!(
                    TAG,
                    "{} {} = {} 超出上限 100，已截断为 100。",
                    context,
                    name,
                    v
                );
                *slot = Some(100);
            }
        }
    }
}

/// `[control_flow_entanglement]` 顶层配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControlFlowEntanglementConfig {
    /// 是否启用该 Pass（关闭时输出跳过日志并返回）。
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与纠缠的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_pct: u8,
    /// 函数原始基本块数超过该值时整函数跳过（安全阀）；`0` 表示无上限。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub skip_total_blocks: usize,
    /// 单函数新增块预算上限（trampoline、twin 与克隆垃圾块）；`0` 表示不处理站点。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub max_added_blocks: usize,
    /// 无条件 `br` 未被 `twin_pct` 命中时参与普通谓词守卫的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub uncond_pct: u8,
    /// 不透明谓词强度层级（`fast` / `medium` / `heavy` / `mixed` 按 4:2:1 加权）。
    pub pred_level: PredLevel,
    /// 每条受守卫边的假分支使用同函数内真实基本块作为目标的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub real_block_pct: u8,
    /// 条件分支 `br i1` 参与纠缠的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub cond_br_pct: u8,
    /// `switch` 目标 trampoline 纠缠的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub switch_pct: u8,
    /// `invoke` 正常后继边参与纠缠的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub invoke_pct: u8,
    /// 无条件边改写为运行期可变语义双胞胎分支的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub twin_pct: u8,
}

impl Default for ControlFlowEntanglementConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 65,
            skip_total_blocks: SKIP_TOTAL_BLOCKS,
            max_added_blocks: 384,
            uncond_pct: 70,
            pred_level: PredLevel::Mixed,
            real_block_pct: 75,
            cond_br_pct: 70,
            switch_pct: 70,
            invoke_pct: 70,
            twin_pct: 70,
        }
    }
}

impl ControlFlowEntanglementConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }
        if self.other_pct > 100 {
            pwarn!(
                TAG,
                "[control_flow_entanglement] other_pct = {} 超出上限 100，已截断为 100。",
                self.other_pct
            );
            self.other_pct = 100;
        }
        for (name, slot) in [
            ("uncond_pct", &mut self.uncond_pct),
            ("real_block_pct", &mut self.real_block_pct),
            ("cond_br_pct", &mut self.cond_br_pct),
            ("switch_pct", &mut self.switch_pct),
            ("invoke_pct", &mut self.invoke_pct),
            ("twin_pct", &mut self.twin_pct),
        ] {
            if *slot > 100 {
                pwarn!(
                    TAG,
                    "[control_flow_entanglement] {} = {} 超出上限 100，已截断为 100。",
                    name,
                    *slot
                );
                *slot = 100;
            }
        }
    }
}
