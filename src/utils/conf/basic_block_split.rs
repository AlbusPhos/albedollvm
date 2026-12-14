// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/basic_block_split.rs

//! `[basic_block_split]` 配置段：基本块切分与不透明谓词守卫边的强度与预算。
//! 选函数复用 [`super::target_func::TargetFuncConfig`]；未命中规则时由本段
//! `prob_pct` 决定是否启用。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

/// 不透明谓词强度层级（对应 `lib-unknown-opaque` 的 fast/medium/heavy 三层）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PredLevel {
    /// 仅 fast 层（~10~120ns）：默认值，适合热路径
    #[default]
    Fast,
    /// 仅 medium 层（~60~1000ns）
    Medium,
    /// 仅 heavy 层（~1.2~4.5µs）：只适合低频边
    Heavy,
    /// 按 fast:medium:heavy = 4:2:1 加权随机（与 `lib-unknown-opaque` 的 `opaque_true!` 默认权重一致）
    Mixed,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct BasicBlockSplitConfig {
    /// 是否启用 BasicBlockSplit Pass（默认 true）
    pub enabled: bool,
    /// 未命中任何 target_func 规则的函数，按该百分比概率 (0..=100) 参与混淆（默认 65）
    pub prob_pct: u8,
    /// 概率未命中时，对最大的前 N 个基本块仍强制切分（默认 3）
    pub mandatory_blocks: usize,
    /// 函数基本块数超过该上限时整函数跳过（默认 512）
    pub max_total_blocks: usize,
    /// 基本块参与切分所需的最小指令数（不含 PHI/dbg/alloca 与终结符，默认 5）
    pub min_block_insts: usize,
    /// 每段子块的最小指令数下限（默认 2）
    pub min_segment_insts: usize,
    /// 单块随机切分刀数的上限（实际刀数 1..=该值，默认 10）
    pub max_splits_per_block: usize,
    /// 单函数新增基本块（切分子块 + 垃圾块）的预算上限（默认 30）
    pub max_added_blocks: usize,
    /// 每条守卫边生成的垃圾块数下限（默认 1）
    pub bogus_min: usize,
    /// 每条守卫边生成的垃圾块数上限（默认 3）
    pub bogus_max: usize,
    /// 不透明谓词强度层级（默认 fast）
    pub pred_level: PredLevel,
    /// 门控粒度：`true`（默认）按基本块过滤——含 token 型指令、musttail 调用或
    /// EH/间接跳转终结符的块不切分，其余块正常切分；`false` 恢复旧整函数语义：
    /// 函数内任一处命中即整函数跳过，含 unwind 的函数将基本不被覆盖。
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
