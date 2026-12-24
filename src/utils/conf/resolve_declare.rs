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

/// 系统库白名单的强制程度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WhitelistMode {
    /// 只解析位于目标平台系统库白名单中的符号（默认）。
    #[default]
    Strict,
    /// 白名单之外的符号仅在 `target_func` 显式启用本 Pass 时解析。
    Extra,
    /// 关闭白名单闸门（仍拦截 Mangled 声明、`llvm.*` 内部符号与永久拒绝名单；
    /// delayed-load 槽默认拦截，`resolve_delay_load = true` 时放行）。
    Off,
}

/// `target_func` 规则中 `resolve_declare` 的专有覆盖配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResolveDeclareRuleConfig {
    /// 覆盖全局 `resolve_declare.other_level`；未设置时回退全局 `other_level`。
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
    /// 将 `compiler_builtins::mem` 编译为 IR 注入每个 CGU，本地化 mem/str 符号（默认 false）；
    /// 仅在非 Windows 且模块未定义相关符号时注入。
    pub stub_mem_builtins: bool,
    /// 将 `llvm.pow` 等数学内建提升为 libm 动态解析（默认 false）；仅当替代导出名位于
    /// 目标平台白名单时提升。
    pub resolve_math_intrinsics: bool,
    /// 系统库白名单强制程度（默认 `strict`）。
    pub whitelist: WhitelistMode,
    /// 是否解析标记为 `dso_local` 的外部声明（默认 false，保持跳过）。
    pub resolve_dso_local: bool,
    /// 是否解析 delayed-load 槽（`__imp_load_*`，默认 false）。
    pub resolve_delay_load: bool,
}

impl Default for ResolveDeclareConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            other_level: 1,
            other_pct: 100,
            stub_mem_builtins: false,
            resolve_math_intrinsics: false,
            whitelist: WhitelistMode::Strict,
            resolve_dso_local: false,
            resolve_delay_load: false,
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

    #[test]
    fn test_whitelist_mode_default_and_parsing() {
        let default: ResolveDeclareConfig = toml::from_str("").expect("空配置");
        assert_eq!(default.whitelist, WhitelistMode::Strict);
        assert!(!default.resolve_dso_local);
        assert!(!default.resolve_delay_load);

        let cfg: ResolveDeclareConfig = toml::from_str(
            r#"
            whitelist = "extra"
            resolve_dso_local = true
            resolve_delay_load = true
            "#,
        )
        .expect("whitelist / resolve_dso_local / resolve_delay_load 应可解析");
        assert_eq!(cfg.whitelist, WhitelistMode::Extra);
        assert!(cfg.resolve_dso_local);
        assert!(cfg.resolve_delay_load);

        assert!(toml::from_str::<ResolveDeclareConfig>(r#"whitelist = "bogus""#).is_err());
    }
}
