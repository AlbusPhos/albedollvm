// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

// tests/passes/basic_block_split/test_ir_whole_function_gating.rs
//
// 场景：per_block_skip = false 时恢复旧整函数门控——含 invoke 的函数整体
// 跳过（其正常后继块也不切分）；无 EH 形态的函数正常切分。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i32 @{name}(");
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let rest = &ir[start..];
    let end = rest[1..].find("\ndefine ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [basic_block_split]
        enabled = true
        prob_pct = 100
        per_block_skip = false
    "#;

    let (ir, _logs) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", toml);

    let eh_func = func_region(&ir, "eh_func");
    assert!(
        !eh_func.contains("bbs.split"),
        "整函数门控模式下含 invoke 的函数应整体跳过:\n{eh_func}"
    );

    let long_straight = func_region(&ir, "long_straight");
    assert!(
        long_straight.contains("bbs.split"),
        "无 EH 形态的函数应正常切分:\n{long_straight}"
    );
}
