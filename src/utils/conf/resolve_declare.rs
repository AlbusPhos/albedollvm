// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/resolve_declare.rs

//! `[resolve_declare]` 动态导入解析 Pass 配置；符号匹配复用
//! [`super::target_func::TargetFuncConfig`]。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

const MIN_OBF_LEVEL: u8 = 0;
const MAX_OBF_LEVEL: u8 = 3;

/// `target_func` 规则中 `resolve_declare` 的专有覆盖配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResolveDeclareRuleConfig {
    /// 覆盖全局 `resolve_declare.other_level`；未设置时回退全局默认。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::opt_u8")]
    pub level: Option<u8>,
}

impl ResolveDeclareRuleConfig {
    pub(super) fn finalize(&mut self, rule_index: usize) {
        if let Some(level) = self.level {
            let context =
                format!("[[target_func.rules]] #{rule_index} passes.resolve_declare.level");
            self.level = Some(clamp_level(&context, level));
        }
    }
}

/// `[resolve_declare]` 顶层配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResolveDeclareConfig {
    pub enabled: bool,
    /// 未命中 target_func 规则时的默认混淆等级：`0` 为 `obfstr`，`1..=3` 为 `obfstr2`。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_level: u8,
    /// 未命中 target_func 规则时的启用概率 (0..=100)。
    #[serde(deserialize_with = "crate::utils::conf::clamped_de::u8")]
    pub other_pct: u8,
    /// 将 `compiler_builtins::mem` 编译为 IR 注入每个 CGU，本地化 mem/str 符号（默认 false）。
    pub stub_mem_builtins: bool,
    /// 将 `llvm.pow` 等数学内建提升为 libm 动态解析（默认 false）。
    pub resolve_math_intrinsics: bool,
}

impl Default for ResolveDeclareConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_level: 1,
            other_pct: 100,
            stub_mem_builtins: false,
            resolve_math_intrinsics: false,
        }
    }
}

impl ResolveDeclareConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }

        self.other_level = clamp_level("[resolve_declare] other_level", self.other_level);
        if self.other_pct > 100 {
            pwarn!(
                TAG,
                "[resolve_declare] other_pct = {} 超出 0..=100 范围，已截断为 100。",
                self.other_pct
            );
            self.other_pct = 100;
        }
    }

    /// 命中规则后的最终等级：优先使用规则等级，否则回退到 `other_level`。
    #[inline]
    #[must_use]
    pub fn effective_level(&self, rule_level: Option<u8>) -> u8 {
        clamp_level(
            "[resolve_declare] rule level",
            rule_level.unwrap_or(self.other_level),
        )
    }
}

#[inline]
fn clamp_level(context: &str, level: u8) -> u8 {
    if !(MIN_OBF_LEVEL..=MAX_OBF_LEVEL).contains(&level) {
        let clamped = level.clamp(MIN_OBF_LEVEL, MAX_OBF_LEVEL);
        pwarn!(
            TAG,
            "{} = {} 超出 {}..={} 范围，已调整为 {}。",
            context,
            level,
            MIN_OBF_LEVEL,
            MAX_OBF_LEVEL,
            clamped
        );
        clamped
    } else {
        level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_effective_level() {
        let cfg = ResolveDeclareConfig {
            other_level: 2,
            ..ResolveDeclareConfig::default()
        };
        assert_eq!(cfg.effective_level(None), 2);
        assert_eq!(cfg.effective_level(Some(0)), 0);
        assert_eq!(cfg.effective_level(Some(9)), 3);
    }
}
