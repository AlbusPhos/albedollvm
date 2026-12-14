// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

// tests/passes/basic_block_split/test_ir_max_blocks_skip.rs
//
// 场景：块数超过 max_total_blocks 的函数整函数跳过（此处 loopy 有 3 块，
// 上限设 2）；块数不超限的函数正常切分。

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
        max_total_blocks = 2
    "#;

    let (ir, _logs) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", toml);

    let loopy = func_region(&ir, "loopy");
    assert!(
        !loopy.contains("bbs.split"),
        "块数超限的函数应整函数跳过:\n{loopy}"
    );

    let long_straight = func_region(&ir, "long_straight");
    assert!(
        long_straight.contains("bbs.split"),
        "块数不超限的函数应正常切分:\n{long_straight}"
    );
}
