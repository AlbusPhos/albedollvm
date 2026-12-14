// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

// tests/passes/basic_block_split/test_ir_disabled.rs
//
// 场景：配置禁用时，IR 必须原样保留（不链接谓词桩、不新增任何块）。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [basic_block_split]
        enabled = false
        prob_pct = 100
    "#;

    let (ir, logs) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", toml);
    assert!(
        logs.contains("Pass 已在配置中禁用，跳过。"),
        "logs:\n{logs}"
    );
    assert!(!ir.contains("bbs.split"), "禁用时不应有切分子块:\n{ir}");
    assert!(!ir.contains("__bbs_opaque_state"));
    assert!(
        !ir.contains("_llvm_bbs_pred_"),
        "禁用时不应链接谓词桩:\n{ir}"
    );
    assert!(ir.contains("@long_straight"), "原函数应保留:\n{ir}");
}
