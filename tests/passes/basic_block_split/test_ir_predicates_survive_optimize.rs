// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

// tests/passes/basic_block_split/test_ir_predicates_survive_optimize.rs
//
// 场景：守卫边在后续 instcombine/simplifycfg/adce 后不得被折叠删除——
// 谓词桩的 black_box + 原子 nonce + noinline 三重屏障应保住 bogus 边与调用。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [basic_block_split]
        enabled = true
        prob_pct = 100
        pred_level = "mixed"
    "#;

    let (ir, _logs) = common::run_opt(
        "basic_block_split",
        "bbs.ll",
        "bbs,instcombine,simplifycfg,adce,verify",
        toml,
    );

    let pred_calls = ir.matches("call i1 @_llvm_bbs_pred_").count();
    assert!(
        pred_calls >= 1,
        "优化后谓词调用应存活 (实际 {pred_calls} 处):\n{ir}"
    );
    assert!(ir.contains("bbs.bogus"), "优化后垃圾块应存活:\n{ir}");
    assert!(
        ir.contains("load volatile i32"),
        "噪声 volatile 加载应存活:\n{ir}"
    );
}
