// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// src/utils/conf/resolve_declare.rs

//! `[resolve_declare]` 动态导入解析 Pass 的专属配置。
//!
//! 符号的“是否命中 / 概率抽样 / 分级”统一复用
//! [`super::target_func::TargetFuncConfig`]；本模块只负责该 Pass 的默认等级、
//! 默认抽样概率、内置运行时符号保留表以及额外的保留名单，避免维护第二套
//! 符号匹配引擎。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

const MIN_OBF_LEVEL: u8 = 0;
const MAX_OBF_LEVEL: u8 = 3;

const fn default_enabled() -> bool {
    true
}
const fn default_level() -> u8 {
    0
}
const fn default_other_pct() -> u8 {
    100
}

/// `[resolve_declare]` 顶层配置
///
/// 示例：
/// ```toml
/// [resolve_declare]
/// enabled = true
/// level = 1
/// other_pct = 100
///
/// # 符号选择 / 排除复用 target_func；未命中规则时由本段 other_pct / level 决定
/// [[target_func.rules]]
/// func = "VirtualProtect"
/// pass = ["resolve_declare"]
/// scope = "import"
/// level = 3
///
/// [[target_func.rules]]
/// func = "malloc"
/// pass = ["resolve_declare"]
/// scope = "import"
/// exclude = true
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ResolveDeclareConfig {
    /// 是否启用 ResolveDeclare Pass（默认 true）
    pub enabled: bool,
    /// 默认混淆等级：`0` 为传统 `obfstr`，`1..=3` 为 `obfstr2`（默认 1）
    pub level: u8,
    /// 未命中任何 target_func 规则时，按该百分比概率 (0..=100) 启用动态解析（默认 100）
    pub other_pct: u8,
    /// 是否把 Rust 原生 `compiler_builtins::mem` 实现编译成 IR 并注入每个 CGU
    /// （默认 false）。
    ///
    /// 启用后，解析桩自身依赖的 `bcmp` / `strlen` / `memcpy` / `memmove` /
    /// `memset` 会绑定到本地 weak 定义，不再出现在最终二进制的未定义动态符号表中。
    ///
    /// 该实现直接转发工具链 `rust-src` 中的 `compiler-builtins/mem` 源码，
    /// 不手写 `rep movsb` 等汇编。需要：
    /// - nightly 工具链（使用 `#![feature(linkage/core_intrinsics)]`）；
    /// - 已安装 `rust-src` 组件；
    pub stub_mem_builtins: bool,
    /// 是否把 `llvm.pow` / `llvm.exp` 等数学内建提升为 libm 动态解析（默认 false）。
    ///
    /// 后端通常会把这类内建展开为对 libm 的真实调用。启用后 Pass 会把内建调用
    /// 改写为普通外部声明并生成解析桩，从而消除 `pow` 等未定义动态符号。
    pub resolve_math_intrinsics: bool,
}

impl Default for ResolveDeclareConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            level: default_level(),
            other_pct: default_other_pct(),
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

        self.level = clamp_level("[resolve_declare] level", self.level);
        if self.other_pct > 100 {
            pwarn!(
                TAG,
                "[resolve_declare] other_pct = {} 超出 0..=100 范围，已截断为 100。",
                self.other_pct
            );
            self.other_pct = 100;
        }
    }

    /// 命中规则后的最终等级：优先使用规则等级，否则回退到本 Pass 默认等级。
    #[inline]
    #[must_use]
    pub fn effective_level(&self, rule_level: Option<u8>) -> u8 {
        clamp_level(
            "[resolve_declare] rule level",
            rule_level.unwrap_or(self.level),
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
            level: 2,
            ..ResolveDeclareConfig::default()
        };
        assert_eq!(cfg.effective_level(None), 2);
        assert_eq!(cfg.effective_level(Some(0)), 0);
        assert_eq!(cfg.effective_level(Some(9)), 3);
    }
}
