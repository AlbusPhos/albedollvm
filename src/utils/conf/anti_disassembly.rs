// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/anti_disassembly.rs

//! `[anti_disassembly]` 配置段：反反汇编模板注入；函数选择复用
//! [`super::target_func::TargetFuncConfig`]，未命中规则时由 `other_pct` 决定。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

const MIN_COUNT: u8 = 1;
const MAX_COUNT: u8 = 8;
const MIN_GARBAGE: u8 = 1;
const MAX_GARBAGE: u8 = 64;

/// `target_func` 规则中 `anti_disassembly` 的专有覆盖配置。
///
/// 未设置的字段回退到全局 `[anti_disassembly]` 配置；`enabled` 与 `other_pct`
/// 只属于全局 Pass 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AntiDisassemblyRuleConfig {
    pub max_sites_per_function: Option<usize>,
    pub block_pct: Option<u8>,
    pub count: Option<u8>,
    pub garbage: Option<u8>,
}

impl AntiDisassemblyRuleConfig {
    /// 将规则覆盖字段叠加到全局配置上，生成单个函数的有效配置。
    pub fn resolve(&self, base: &AntiDisassemblyConfig) -> AntiDisassemblyConfig {
        let mut cfg = base.clone();
        if let Some(v) = self.max_sites_per_function {
            cfg.max_sites_per_function = v;
        }
        if let Some(v) = self.block_pct {
            cfg.block_pct = v;
        }
        if let Some(v) = self.count {
            cfg.count = v;
        }
        if let Some(v) = self.garbage {
            cfg.garbage = v;
        }
        cfg
    }

    pub(super) fn finalize(&mut self, rule_index: usize) {
        let context = format!("[[target_func.rules]] #{rule_index} passes.anti_disassembly");

        if let Some(v) = self.max_sites_per_function
            && v == 0
        {
            pwarn!(
                TAG,
                "{} max_sites_per_function = 0 无意义，已修正为 1。",
                context
            );
            self.max_sites_per_function = Some(1);
        }
        if let Some(v) = self.block_pct {
            self.block_pct = Some(clamp_u8(
                &context,
                "block_pct",
                v,
                0,
                100,
                "超出 0..=100 范围",
            ));
        }
        if let Some(v) = self.count {
            self.count = Some(clamp_u8(
                &context,
                "count",
                v,
                MIN_COUNT,
                MAX_COUNT,
                "超出允许范围",
            ));
        }
        if let Some(v) = self.garbage {
            self.garbage = Some(clamp_u8(
                &context,
                "garbage",
                v,
                MIN_GARBAGE,
                MAX_GARBAGE,
                "超出允许范围",
            ));
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AntiDisassemblyConfig {
    pub enabled: bool,
    /// 未命中 target_func 规则的函数参与注入的概率 (0..=100)。
    pub other_pct: u8,
    /// 单函数最多插入的模板调用数量。
    pub max_sites_per_function: usize,
    /// 候选基本块被选为注入点的概率 (0..=100)。
    pub block_pct: u8,
    /// 传给 `anti_disassembly!(count = ...)` 的块数量。
    pub count: u8,
    /// 传给 `anti_disassembly!(garbage = ...)` 的垃圾字节基准大小。
    pub garbage: u8,
}

impl Default for AntiDisassemblyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_pct: 0,
            max_sites_per_function: 1,
            block_pct: 100,
            count: 1,
            garbage: 8,
        }
    }
}

impl AntiDisassemblyConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }

        self.other_pct = clamp_u8(
            "[anti_disassembly]",
            "other_pct",
            self.other_pct,
            0,
            100,
            "超出 0..=100 范围",
        );
        self.block_pct = clamp_u8(
            "[anti_disassembly]",
            "block_pct",
            self.block_pct,
            0,
            100,
            "超出 0..=100 范围",
        );
        if self.max_sites_per_function == 0 {
            pwarn!(
                TAG,
                "[anti_disassembly] max_sites_per_function = 0 无意义，已修正为 1。"
            );
            self.max_sites_per_function = 1;
        }
        self.count = clamp_u8(
            "[anti_disassembly]",
            "count",
            self.count,
            MIN_COUNT,
            MAX_COUNT,
            "超出允许范围",
        );
        self.garbage = clamp_u8(
            "[anti_disassembly]",
            "garbage",
            self.garbage,
            MIN_GARBAGE,
            MAX_GARBAGE,
            "超出允许范围",
        );
    }
}

fn clamp_u8(context: &str, field: &str, value: u8, min: u8, max: u8, reason: &str) -> u8 {
    if value < min || value > max {
        let clamped = value.clamp(min, max);
        pwarn!(
            TAG,
            "{} {} = {} {} ({}..={})，已调整为 {}。",
            context,
            field,
            value,
            reason,
            min,
            max,
            clamped
        );
        clamped
    } else {
        value
    }
}
