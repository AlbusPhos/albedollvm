// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/basic_block_split.rs

//! `[basic_block_split]` 配置段：切分强度与预算；选函数复用
//! [`super::target_func::TargetFuncConfig`]，未命中规则时由 `prob_pct` 决定。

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

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct BasicBlockSplitConfig {
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与混淆的概率 (0..=100)。
    pub prob_pct: u8,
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
    /// `true` 按块过滤受限块；`false` 为整函数跳过语义。
    pub per_block_skip: bool,
}

impl Default for BasicBlockSplitConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            prob_pct: 65,
            mandatory_blocks: 3,
            max_total_blocks: 512,
            min_block_insts: 5,
            min_segment_insts: 2,
            max_splits_per_block: 10,
            max_added_blocks: 30,
            bogus_min: 1,
            bogus_max: 3,
            pred_level: PredLevel::Fast,
            per_block_skip: true,
        }
    }
}

impl BasicBlockSplitConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }
        if self.prob_pct > 100 {
            pwarn!(
                TAG,
                "[basic_block_split] prob_pct = {} 超出上限 100，已截断为 100。",
                self.prob_pct
            );
            self.prob_pct = 100;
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
