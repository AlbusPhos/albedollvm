// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/stubs/predicates.rs

//! `control_flow_entanglement` 不透明谓词桩规格与 IR 生成。

use std::sync::LazyLock;

/// `control_flow_entanglement` 不透明谓词桩的强度层级（与 `lib-unknown-opaque` 的三层模块对应）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpaquePredicateTier {
    /// fast 层（4 个谓词，~10~120ns）
    Fast,
    /// medium 层（4 个谓词，~60~1000ns）
    Medium,
    /// heavy 层（2 个谓词，~1.2~4.5µs）
    Heavy,
}

/// 不透明谓词桩的常量真值类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpaquePredicatePolarity {
    /// 任意输入下恒返 true。
    AlwaysTrue,
    /// 任意输入下恒返 false。
    AlwaysFalse,
}

impl OpaquePredicatePolarity {
    pub(crate) fn as_bool(self) -> bool {
        matches!(self, Self::AlwaysTrue)
    }
}

/// 一条不透明谓词桩的规格。
#[derive(Debug, Clone, Copy)]
pub(crate) struct OpaquePredicateSpec {
    /// 链接进目标模块后的外部符号名（`extern "C"` 导出）
    pub(crate) name: &'static str,
    /// 强度层级
    pub(crate) tier: OpaquePredicateTier,
    /// `lib_unknown_opaque::calc::…` 内的计算函数全路径（返回掩码令牌）
    pub(crate) calc_fn: &'static str,
    /// 该桩在运行时恒定返回的真值类别。
    pub(crate) polarity: OpaquePredicatePolarity,
}

impl OpaquePredicateSpec {
    /// `t_*` 族在 `n = false` 时取真、`f_*` 族在 `n = false` 时取假；
    /// 传入 `n` 翻转可得到目标常量极性。
    fn calc_n_arg(&self) -> bool {
        let false_family = self.calc_fn.contains("::f_");
        match self.polarity {
            OpaquePredicatePolarity::AlwaysTrue => false_family,
            OpaquePredicatePolarity::AlwaysFalse => !false_family,
        }
    }
}

/// 全部不透明谓词桩规格（fast ×4、medium ×4、heavy ×2），每层各含恒真与恒假谓词。
pub(crate) const PREDICATES: &[OpaquePredicateSpec] = &[
    OpaquePredicateSpec {
        name: "_llvm_pred_mba_identity",
        tier: OpaquePredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::t_mba_identity",
        polarity: OpaquePredicatePolarity::AlwaysTrue,
    },
    OpaquePredicateSpec {
        name: "_llvm_pred_fib_gcd_identity",
        tier: OpaquePredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::f_fib_gcd_identity",
        polarity: OpaquePredicatePolarity::AlwaysFalse,
    },
    OpaquePredicateSpec {
        name: "_llvm_pred_odd_square_mod8",
        tier: OpaquePredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::t_odd_square_mod8",
        polarity: OpaquePredicatePolarity::AlwaysTrue,
    },
    OpaquePredicateSpec {
        name: "_llvm_pred_pell_equation",
        tier: OpaquePredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::f_pell_equation",
        polarity: OpaquePredicatePolarity::AlwaysFalse,
    },
    OpaquePredicateSpec {
        name: "_llvm_pred_kaprekar_6174",
        tier: OpaquePredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::t_kaprekar_6174",
        polarity: OpaquePredicatePolarity::AlwaysTrue,
    },
    OpaquePredicateSpec {
        name: "_llvm_pred_collatz_convergence",
        tier: OpaquePredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::f_collatz_convergence",
        polarity: OpaquePredicatePolarity::AlwaysFalse,
    },
    OpaquePredicateSpec {
        name: "_llvm_pred_lagrange_four_squares",
        tier: OpaquePredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::t_lagrange_four_squares",
        polarity: OpaquePredicatePolarity::AlwaysTrue,
    },
    OpaquePredicateSpec {
        name: "_llvm_pred_two_squares_4k3",
        tier: OpaquePredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::f_two_squares_4k3",
        polarity: OpaquePredicatePolarity::AlwaysFalse,
    },
    OpaquePredicateSpec {
        name: "_llvm_pred_adjacent_cubic_primes",
        tier: OpaquePredicateTier::Heavy,
        calc_fn: "lib_unknown_opaque::calc::heavy::t_adjacent_cubic_primes",
        polarity: OpaquePredicatePolarity::AlwaysTrue,
    },
    OpaquePredicateSpec {
        name: "_llvm_pred_goldbach_even_split",
        tier: OpaquePredicateTier::Heavy,
        calc_fn: "lib_unknown_opaque::calc::heavy::f_goldbach_even_split",
        polarity: OpaquePredicatePolarity::AlwaysFalse,
    },
];

/// 谓词桩临时工程额外依赖：直接依赖 `lib-unknown-opaque`，避免为谓词桩引入
/// `lib-unknown` facade 的默认特性。
const PREDICATE_DEP: &str =
    r#"lib-unknown-opaque = { version = "0.8.1", default-features = false }"#;

/// 生成 `control_flow_entanglement` 的不透明谓词桩 LLVM IR（进程内缓存）。
static PREDICATES_IR: LazyLock<Result<String, String>> = LazyLock::new(compile_predicates_ir);

/// 生成 `control_flow_entanglement` 的不透明谓词桩 LLVM IR（进程内缓存）。
pub(crate) fn predicates_ir() -> Result<String, String> {
    PREDICATES_IR.clone()
}

fn compile_predicates_ir() -> Result<String, String> {
    let mut fn_codes: Vec<String> = Vec::with_capacity(PREDICATES.len());
    for spec in PREDICATES {
        fn_codes.push(format!(
            r#"#[inline(always)]
#[unsafe(no_mangle)]
pub extern "C" fn {name}(x: u64) -> bool {{
    match lib_unknown_opaque::verify({calc_fn}(x, {n_arg})) {{
        Ok((b, _)) => b,
        Err(_) => {fallback},
    }}
}}"#,
            name = spec.name,
            calc_fn = spec.calc_fn,
            n_arg = spec.calc_n_arg(),
            fallback = spec.polarity.as_bool(),
        ));
    }
    super::super::rs2ir::compile_ir_unit(&fn_codes, PREDICATE_DEP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predicate_polarity_matches_calc_family_and_n_arg() {
        for spec in PREDICATES {
            let false_family = spec.calc_fn.contains("::f_");
            // n=false 时 t_* 返回 true、f_* 返回 false；n=true 翻转结果。
            let base = !false_family;
            let actual = if spec.calc_n_arg() { !base } else { base };
            assert_eq!(
                actual,
                spec.polarity.as_bool(),
                "谓词 {} 的 calc_n_arg 与目标极性不一致",
                spec.name
            );
        }
        // 每个 tier 都必须同时具备恒真和恒假候选，供守卫随机选类。
        for tier in [
            OpaquePredicateTier::Fast,
            OpaquePredicateTier::Medium,
            OpaquePredicateTier::Heavy,
        ] {
            for polarity in [
                OpaquePredicatePolarity::AlwaysTrue,
                OpaquePredicatePolarity::AlwaysFalse,
            ] {
                assert!(
                    PREDICATES
                        .iter()
                        .any(|spec| spec.tier == tier && spec.polarity == polarity),
                    "tier {tier:?} 缺少 {polarity:?} 谓词"
                );
            }
        }
    }
}
