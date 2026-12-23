// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/rust_remove_panic.rs

//! `[rust_remove_panic]` 配置：panic 终止方式、退出码校验与规则级覆盖。
//!
//! 规则级配置 [`RustRemovePanicRuleConfig`] 由 `target_func` 的 `PassRule` 包装；
//! 在 `target_func.rs` 注册 `RustRemovePanic` 变体之前，决策 helper
//! [`RustRemovePanicConfig::decide`] 只能返回全局配置。

use serde::Deserialize;

use super::TAG;
use super::target_func::{TargetDecision, TargetFuncConfig};
use crate::pwarn;

/// C `exit` 退出码的有效范围（POSIX 只保留低 8 位）。
const MAX_EXIT_CODE: i32 = 255;

/// Panic 替换模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanicMode {
    /// 调用 C 标准库 `void @exit(i32)`
    #[default]
    Exit,
    /// 调用 LLVM 内建函数 `void @llvm.trap()`（x86 下为 `ud2`，ARM64 下为 `brk`）
    Trap,
}

/// `target_func` 规则中 `rust_remove_panic` 的专有覆盖配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RustRemovePanicRuleConfig {
    /// 覆盖全局 `rust_remove_panic.mode`。
    pub mode: Option<PanicMode>,
    /// 覆盖全局 `rust_remove_panic.exit_code`。
    pub exit_code: Option<i32>,
}

impl RustRemovePanicRuleConfig {
    pub(super) fn finalize(&mut self, rule_index: usize) {
        if let Some(code) = self.exit_code
            && !(0..=MAX_EXIT_CODE).contains(&code)
        {
            pwarn!(
                TAG,
                "[[target_func.rules]] #{} passes.rust_remove_panic.exit_code = {} 超出 0..={} 范围，POSIX 只保留低 8 位。",
                rule_index,
                code,
                MAX_EXIT_CODE
            );
        }
    }
}

/// 单个 panic 符号的最终处理参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanicAction {
    pub mode: PanicMode,
    pub exit_code: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RustRemovePanicConfig {
    pub enabled: bool,
    pub mode: PanicMode,
    pub exit_code: i32,
    /// 把 panic 函数的间接引用（函数指针表、全局初始化器、GlobalAlias）
    /// 重定向到内部终止桩（默认 false）。
    pub redirect_indirect: bool,
}

impl Default for RustRemovePanicConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: PanicMode::Exit,
            exit_code: 101,
            redirect_indirect: false,
        }
    }
}

impl RustRemovePanicConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }
        if !(0..=MAX_EXIT_CODE).contains(&self.exit_code) {
            pwarn!(
                TAG,
                "[rust_remove_panic] exit_code = {} 超出 0..={} 范围，POSIX 只保留低 8 位。",
                self.exit_code,
                MAX_EXIT_CODE
            );
        }
    }

    /// `exit_code` 的 i32 位模式（负值按补码传递，不做截断）。
    #[inline]
    #[must_use]
    pub const fn exit_code_bits(&self) -> u32 {
        self.exit_code as u32
    }

    /// 按 `target_func` 规则决定单个 panic 符号的处理参数。
    ///
    /// `target_func.rs` 尚未注册 `rust_remove_panic` 的 [`super::target_func::PassRule`]
    /// 变体，因此当前只能区分“排除 / 未排除”：命中专有配置时返回全局值。
    #[must_use]
    pub fn decide(&self, raw_name: &str, target_func: &TargetFuncConfig) -> Option<PanicAction> {
        if !self.enabled {
            return None;
        }
        match target_func.decide(raw_name, "rust_remove_panic") {
            TargetDecision::Skip => None,
            TargetDecision::Explicit { .. } | TargetDecision::Abstain => Some(PanicAction {
                mode: self.mode,
                exit_code: self.exit_code,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::utils::conf::target_func::TargetFuncRule;

    #[test]
    fn test_rule_config_finalize_keeps_out_of_range_exit_code() {
        let mut rule = RustRemovePanicRuleConfig {
            mode: Some(PanicMode::Trap),
            exit_code: Some(300),
        };
        rule.finalize(0);
        assert_eq!(rule.exit_code, Some(300));

        let mut ok = RustRemovePanicRuleConfig {
            mode: None,
            exit_code: Some(101),
        };
        ok.finalize(0);
        assert_eq!(ok.exit_code, Some(101));
        assert_eq!(ok.mode, None);
    }

    #[test]
    fn test_decide_respects_target_func_exclusion() {
        let cfg = RustRemovePanicConfig::default();
        let excluded = TargetFuncConfig {
            rules: vec![TargetFuncRule {
                func: Some("panic_fmt".to_owned()),
                path: vec!["core".to_owned(), "panicking".to_owned()],
                passes: HashMap::new(),
                exclude: true,
                scope: Default::default(),
            }],
        };
        assert_eq!(
            cfg.decide(
                "_ZN4core9panicking9panic_fmt17h1234567890abcdefE",
                &excluded
            ),
            None
        );
        assert_eq!(
            cfg.decide(
                "_ZN4core9panicking9panic_fmt17h1234567890abcdefE",
                &TargetFuncConfig::default()
            ),
            Some(PanicAction {
                mode: PanicMode::Exit,
                exit_code: 101,
            })
        );
        assert_eq!(
            RustRemovePanicConfig {
                enabled: false,
                ..RustRemovePanicConfig::default()
            }
            .decide("anything", &TargetFuncConfig::default()),
            None
        );
    }

    #[test]
    fn test_exit_code_bits_preserves_negative_values() {
        let cfg = RustRemovePanicConfig {
            exit_code: -1,
            ..RustRemovePanicConfig::default()
        };
        assert_eq!(cfg.exit_code_bits(), u32::MAX);
    }
}
