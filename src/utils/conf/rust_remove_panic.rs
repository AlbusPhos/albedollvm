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
//! 规则级配置 [`RustRemovePanicRuleConfig`] 由 `target_func` 的
//! `PassRule::RustRemovePanic` 包装；[`RustRemovePanicConfig::decide`] 按规则覆盖
//! `mode` / `exit_code`，未覆盖时继承全局配置。

use serde::Deserialize;

use super::TAG;
use super::target_func::{PassRule, TargetDecision, TargetFuncConfig};
use crate::pwarn;

/// C `exit` 退出码的有效范围；`finalize()` 将越界值告警并截断到该范围（POSIX 只保留低 8 位）。
const MAX_EXIT_CODE: i32 = 255;

/// Panic 替换模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanicMode {
    /// 调用 C 标准库 `void @exit(i32)`（声明类型不兼容时改用专有 internal trap 定义）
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
    /// 覆盖全局 `rust_remove_panic.exit_code`；越界告警并截断到 `0..=255`。
    pub exit_code: Option<i32>,
}

impl RustRemovePanicRuleConfig {
    pub(super) fn finalize(&mut self, rule_index: usize) {
        if let Some(code) = self.exit_code
            && !(0..=MAX_EXIT_CODE).contains(&code)
        {
            let clamped = code.clamp(0, MAX_EXIT_CODE);
            pwarn!(
                TAG,
                "[[target_func.rules]] #{} passes.rust_remove_panic.exit_code = {} 超出 0..={} 范围，已截断为 {}。",
                rule_index,
                code,
                MAX_EXIT_CODE,
                clamped
            );
            self.exit_code = Some(clamped);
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
    /// 是否启用该 Pass（关闭时输出跳过日志并返回）。
    pub enabled: bool,
    /// panic 终止模式（`exit` / `trap`）。
    pub mode: PanicMode,
    /// `exit` 模式退出码；`finalize()` 将越界值告警并截断到 `0..=255`。
    pub exit_code: i32,
    /// 把 panic 外部声明的非直接调用指令引用与初始化器就是该符号的
    /// 全局变量重定向到内部终止桩；聚合常量与 `GlobalAlias` 保持原样（默认 false）。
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
            let clamped = self.exit_code.clamp(0, MAX_EXIT_CODE);
            pwarn!(
                TAG,
                "[rust_remove_panic] exit_code = {} 超出 0..={} 范围，已截断为 {}。",
                self.exit_code,
                MAX_EXIT_CODE,
                clamped
            );
            self.exit_code = clamped;
        }
    }

    /// `exit_code` 的 i32 位模式；经 `finalize()` 后始终非负且不超过 255。
    #[inline]
    #[must_use]
    pub const fn exit_code_bits(&self) -> u32 {
        self.exit_code as u32
    }

    /// 按 `target_func` 规则决定单个 panic 符号的处理参数。
    ///
    /// `enabled = false` 或排除规则命中时返回 `None`；规则中的 `rust_remove_panic`
    /// 专有配置可覆盖 `mode` / `exit_code`，未覆盖字段与未命中规则时继承全局配置。
    #[must_use]
    pub fn decide(&self, raw_name: &str, target_func: &TargetFuncConfig) -> Option<PanicAction> {
        if !self.enabled {
            return None;
        }
        let global = PanicAction {
            mode: self.mode,
            exit_code: self.exit_code,
        };
        match target_func.decide(raw_name, "rust_remove_panic") {
            TargetDecision::Skip => None,
            TargetDecision::Explicit { config } => {
                let rule = config.and_then(PassRule::as_rust_remove_panic);
                Some(PanicAction {
                    mode: rule.and_then(|rule| rule.mode).unwrap_or(global.mode),
                    exit_code: rule
                        .and_then(|rule| rule.exit_code)
                        .unwrap_or(global.exit_code),
                })
            }
            TargetDecision::Abstain => Some(global),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::utils::conf::target_func::TargetFuncRule;

    #[test]
    fn test_finalize_clamps_out_of_range_exit_code() {
        let mut rule = RustRemovePanicRuleConfig {
            mode: Some(PanicMode::Trap),
            exit_code: Some(300),
        };
        rule.finalize(0);
        assert_eq!(rule.exit_code, Some(255));

        let mut negative_rule = RustRemovePanicRuleConfig {
            mode: None,
            exit_code: Some(-1),
        };
        negative_rule.finalize(0);
        assert_eq!(negative_rule.exit_code, Some(0));

        let mut ok = RustRemovePanicRuleConfig {
            mode: None,
            exit_code: Some(101),
        };
        ok.finalize(0);
        assert_eq!(ok.exit_code, Some(101));
        assert_eq!(ok.mode, None);

        let mut global_high = RustRemovePanicConfig {
            exit_code: 300,
            ..RustRemovePanicConfig::default()
        };
        global_high.finalize();
        assert_eq!(global_high.exit_code, 255);

        let mut global_low = RustRemovePanicConfig {
            exit_code: -1,
            ..RustRemovePanicConfig::default()
        };
        global_low.finalize();
        assert_eq!(global_low.exit_code, 0);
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
    fn test_decide_applies_rule_overrides() {
        let panic_name = "_ZN4core9panicking9panic_fmt17h1234567890abcdefE";
        let rule = |mode: Option<PanicMode>, exit_code: Option<i32>| TargetFuncConfig {
            rules: vec![TargetFuncRule {
                func: Some("panic_fmt".to_owned()),
                path: Vec::new(),
                passes: HashMap::from([(
                    "rust_remove_panic".to_owned(),
                    PassRule::RustRemovePanic(RustRemovePanicRuleConfig { mode, exit_code }),
                )]),
                exclude: false,
                scope: Default::default(),
            }],
        };
        let cfg = RustRemovePanicConfig::default();

        assert_eq!(
            cfg.decide(panic_name, &rule(Some(PanicMode::Trap), Some(7))),
            Some(PanicAction {
                mode: PanicMode::Trap,
                exit_code: 7,
            })
        );
        // 部分覆盖：未设置字段继承全局。
        assert_eq!(
            cfg.decide(panic_name, &rule(None, Some(3))),
            Some(PanicAction {
                mode: PanicMode::Exit,
                exit_code: 3,
            })
        );
        // 空规则表继承全局。
        assert_eq!(
            cfg.decide(panic_name, &rule(None, None)),
            Some(PanicAction {
                mode: PanicMode::Exit,
                exit_code: 101,
            })
        );
    }

    #[test]
    fn test_exit_code_bits_uses_twos_complement_for_direct_construction() {
        let cfg = RustRemovePanicConfig {
            exit_code: -1,
            ..RustRemovePanicConfig::default()
        };
        assert_eq!(cfg.exit_code_bits(), u32::MAX);
    }
}
