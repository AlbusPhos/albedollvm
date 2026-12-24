// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/basic_block_split.rs

//! `[basic_block_split]` 配置段：纯基本块切分强度与预算；选函数复用
//! [`super::target_func::TargetFuncConfig`]，未命中规则时由 `other_pct` 决定。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

/// `target_func` 规则中 `basic_block_split` 的专有覆盖配置。
///
/// 未设置的字段回退到全局 `[basic_block_split]` 配置；`enabled` 和 `other_pct`
/// 只属于全局 Pass 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BasicBlockSplitRuleConfig {
    /// 规则覆盖的单函数新增切分子块预算上限；`0` 表示不切分。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub max_added_blocks: Option<usize>,
    /// 规则覆盖的目标预算利用率（0..=100）；`0` 表示不切分。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub split_pct: Option<u8>,
    /// 规则覆盖的函数原始基本块数跳过阈值；`0` 表示无上限。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_usize")]
    pub skip_total_blocks: Option<usize>,
}

impl BasicBlockSplitRuleConfig {
    /// 将规则覆盖字段叠加到全局配置上，生成单个函数的有效配置。
    pub fn resolve(&self, base: &BasicBlockSplitConfig) -> BasicBlockSplitConfig {
        let mut cfg = base.clone();
        if let Some(v) = self.max_added_blocks {
            cfg.max_added_blocks = v;
        }
        if let Some(v) = self.split_pct {
            cfg.split_pct = v;
        }
        if let Some(v) = self.skip_total_blocks {
            cfg.skip_total_blocks = v;
        }
        cfg
    }

    pub(super) fn finalize(&mut self, rule_index: usize) {
        let context = format!("[[target_func.rules]] #{rule_index} passes.basic_block_split");
        if let Some(v) = self.split_pct
            && v > 100
        {
            pwarn!(
                TAG,
                "{} split_pct = {} 超出上限 100，已截断为 100。",
                context,
                v
            );
            self.split_pct = Some(100);
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BasicBlockSplitConfig {
    /// 是否启用该 Pass（关闭时输出跳过日志并返回）。
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与切分的概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_pct: u8,
    /// 单函数新增切分子块预算上限；`0` 表示不切分。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub max_added_blocks: usize,
    /// 单函数目标新增块预算利用率 (0..=100)；0 表示不切分。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub split_pct: u8,
    /// 函数原始基本块数超过该值时整函数跳过（安全阀）；`0` 表示无上限。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::usize")]
    pub skip_total_blocks: usize,
}

impl Default for BasicBlockSplitConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 65,
            max_added_blocks: 96,
            split_pct: 75,
            skip_total_blocks: 4096,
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
        if self.split_pct > 100 {
            pwarn!(
                TAG,
                "[basic_block_split] split_pct = {} 超出上限 100，已截断为 100。",
                self.split_pct
            );
            self.split_pct = 100;
        }
    }
}
