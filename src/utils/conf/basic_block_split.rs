// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/basic_block_split.rs

//! `[basic_block_split]` 配置段：切分强度与预算；选函数复用
//! [`super::target_func::TargetFuncConfig`]，未命中规则时由 `other_pct` 决定。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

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

/// `target_func` 规则中 `basic_block_split` 的专有覆盖配置。
///
/// 未设置的字段回退到全局 `[basic_block_split]` 配置；`enabled`、`other_pct`
/// 和 `mandatory_blocks` 只属于全局 Pass 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BasicBlockSplitRuleConfig {
    pub max_total_blocks: Option<usize>,
    pub min_block_insts: Option<usize>,
    pub min_segment_insts: Option<usize>,
    pub max_splits_per_block: Option<usize>,
    pub max_added_blocks: Option<usize>,
    pub bogus_min: Option<usize>,
    pub bogus_max: Option<usize>,
    pub pred_level: Option<PredLevel>,
}

impl BasicBlockSplitRuleConfig {
    /// 将规则覆盖字段叠加到全局配置上，生成单个函数的有效配置。
    pub fn resolve(&self, base: &BasicBlockSplitConfig) -> BasicBlockSplitConfig {
        let mut cfg = base.clone();
        if let Some(v) = self.max_total_blocks {
            cfg.max_total_blocks = v;
        }
        if let Some(v) = self.min_block_insts {
            cfg.min_block_insts = v;
        }
        if let Some(v) = self.min_segment_insts {
            cfg.min_segment_insts = v;
        }
        if let Some(v) = self.max_splits_per_block {
            cfg.max_splits_per_block = v;
        }
        if let Some(v) = self.max_added_blocks {
            cfg.max_added_blocks = v;
        }
        if let Some(v) = self.bogus_min {
            cfg.bogus_min = v;
        }
        if let Some(v) = self.bogus_max {
            cfg.bogus_max = v;
        }
        if let Some(v) = self.pred_level {
            cfg.pred_level = v;
        }
        cfg
    }

    pub(super) fn finalize(&mut self, base: &BasicBlockSplitConfig, rule_index: usize) {
        let context = format!("[[target_func.rules]] #{rule_index} passes.basic_block_split");
        if let Some(v) = self.min_segment_insts
            && v == 0
        {
            pwarn!(
                TAG,
                "{} min_segment_insts = 0 无意义，已修正为 1。",
                context
            );
            self.min_segment_insts = Some(1);
        }
        if let Some(v) = self.max_splits_per_block
            && v == 0
        {
            pwarn!(
                TAG,
                "{} max_splits_per_block = 0 无意义，已修正为 1。",
                context
            );
            self.max_splits_per_block = Some(1);
        }
        if let Some(v) = self.bogus_min
            && v == 0
        {
            pwarn!(TAG, "{} bogus_min = 0 不生成垃圾块，已修正为 1。", context);
            self.bogus_min = Some(1);
        }

        let effective_min = self.bogus_min.unwrap_or(base.bogus_min);
        let effective_max = self.bogus_max.unwrap_or(base.bogus_max);
        if effective_max < effective_min {
            pwarn!(
                TAG,
                "{} bogus_max = {} 小于 bogus_min = {}，已修正为 {}。",
                context,
                effective_max,
                effective_min,
                effective_min
            );
            self.bogus_max = Some(effective_min);
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct BasicBlockSplitConfig {
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与混淆的概率 (0..=100)。
    pub other_pct: u8,
    /// 概率未命中时仍强制切分最大的前 N 个块。
    pub mandatory_blocks: usize,
    /// 基本块数超过该值的函数整函数跳过。
    pub max_total_blocks: usize,
    /// 基本块参与切分所需最小指令数（不含 PHI/dbg/alloca 与终结符）。
    pub min_block_insts: usize,
    pub min_segment_insts: usize,
    pub max_splits_per_block: usize,
    /// 单函数新增块（切分子块 + 垃圾块）预算上限。
    pub max_added_blocks: usize,
    pub bogus_min: usize,
    pub bogus_max: usize,
    pub pred_level: PredLevel,
}

impl Default for BasicBlockSplitConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 65,
            mandatory_blocks: 3,
            max_total_blocks: 512,
            min_block_insts: 5,
            min_segment_insts: 2,
            max_splits_per_block: 10,
            max_added_blocks: 30,
            bogus_min: 1,
            bogus_max: 3,
            pred_level: PredLevel::Fast,
        }
    }
}

impl BasicBlockSplitConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }
        if self.other_pct > 100 {
            pwarn!(
                TAG,
                "[basic_block_split] other_pct = {} 超出上限 100，已截断为 100。",
                self.other_pct
            );
            self.other_pct = 100;
        }
        if self.min_segment_insts == 0 {
            pwarn!(
                TAG,
                "[basic_block_split] min_segment_insts = 0 无意义，已修正为 1。"
            );
            self.min_segment_insts = 1;
        }
        if self.max_splits_per_block == 0 {
            pwarn!(
                TAG,
                "[basic_block_split] max_splits_per_block = 0 无意义，已修正为 1。"
            );
            self.max_splits_per_block = 1;
        }
        if self.bogus_min == 0 {
            pwarn!(
                TAG,
                "[basic_block_split] bogus_min = 0 不生成垃圾块，已修正为 1。"
            );
            self.bogus_min = 1;
        }
        if self.bogus_max < self.bogus_min {
            pwarn!(
                TAG,
                "[basic_block_split] bogus_max = {} 小于 bogus_min = {}，已修正为 {}。",
                self.bogus_max,
                self.bogus_min,
                self.bogus_min
            );
            self.bogus_max = self.bogus_min;
        }
    }
}
