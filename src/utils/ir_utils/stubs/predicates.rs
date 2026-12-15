// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/stubs/predicates.rs

//! `basic_block_split` 不透明谓词桩规格与 IR 生成。

use std::sync::LazyLock;

/// `basic_block_split` 不透明谓词桩的强度层级（与 `lib-unknown-opaque` 的三层模块对应）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BbsPredicateTier {
    /// fast 层（4 个谓词，~10~120ns）
    Fast,
    /// medium 层（4 个谓词，~60~1000ns）
    Medium,
    /// heavy 层（2 个谓词，~1.2~4.5µs）
    Heavy,
}

/// 一条不透明谓词桩的规格。
#[derive(Debug, Clone, Copy)]
pub(crate) struct BbsPredicateSpec {
    /// 链接进目标模块后的外部符号名（`extern "C"` 导出）
    pub(crate) name: &'static str,
    /// 强度层级
    pub(crate) tier: BbsPredicateTier,
    /// `lib_unknown_opaque::calc::…` 内的计算函数全路径（返回掩码令牌，恒真构造）
    pub(crate) calc_fn: &'static str,
}

/// 全部不透明谓词桩规格（fast ×4、medium ×4、heavy ×2）。
pub(crate) const PREDICATES: &[BbsPredicateSpec] = &[
    BbsPredicateSpec {
        name: "_llvm_pred_mba_identity",
        tier: BbsPredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::t_mba_identity",
    },
    BbsPredicateSpec {
        name: "_llvm_pred_fib_gcd_identity",
        tier: BbsPredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::f_fib_gcd_identity",
    },
    BbsPredicateSpec {
        name: "_llvm_pred_odd_square_mod8",
        tier: BbsPredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::t_odd_square_mod8",
    },
    BbsPredicateSpec {
        name: "_llvm_pred_pell_equation",
        tier: BbsPredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::f_pell_equation",
    },
    BbsPredicateSpec {
        name: "_llvm_pred_kaprekar_6174",
        tier: BbsPredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::t_kaprekar_6174",
    },
    BbsPredicateSpec {
        name: "_llvm_pred_collatz_convergence",
        tier: BbsPredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::f_collatz_convergence",
    },
    BbsPredicateSpec {
        name: "_llvm_pred_lagrange_four_squares",
        tier: BbsPredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::t_lagrange_four_squares",
    },
    BbsPredicateSpec {
        name: "_llvm_pred_two_squares_4k3",
        tier: BbsPredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::f_two_squares_4k3",
    },
    BbsPredicateSpec {
        name: "_llvm_pred_adjacent_cubic_primes",
        tier: BbsPredicateTier::Heavy,
        calc_fn: "lib_unknown_opaque::calc::heavy::t_adjacent_cubic_primes",
    },
    BbsPredicateSpec {
        name: "_llvm_pred_goldbach_even_split",
        tier: BbsPredicateTier::Heavy,
        calc_fn: "lib_unknown_opaque::calc::heavy::f_goldbach_even_split",
    },
];

/// 谓词桩临时工程额外依赖：直接依赖 `lib-unknown-opaque`，避免为谓词桩引入
/// `lib-unknown` facade 的默认特性。
const PREDICATE_DEP: &str =
    r#"lib-unknown-opaque = { version = "0.8.1", default-features = false }"#;

/// 生成 `basic_block_split` 的不透明谓词桩 LLVM IR（进程内缓存）。
static PREDICATES_IR: LazyLock<Result<String, String>> = LazyLock::new(compile_predicates_ir);

/// 生成 `basic_block_split` 的不透明谓词桩 LLVM IR（进程内缓存）。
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
    lib_unknown_opaque::verify({calc_fn}(x, false)).map(|(b, _)| b).unwrap_or(false)
}}"#,
            name = spec.name,
            calc_fn = spec.calc_fn,
        ));
    }
    super::super::rs2ir::compile_ir_unit(&fn_codes, PREDICATE_DEP)
}
