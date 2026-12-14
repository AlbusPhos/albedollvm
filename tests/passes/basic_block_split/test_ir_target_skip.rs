// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

// tests/passes/basic_block_split/test_ir_target_skip.rs
//
// 场景：target_func 显式排除某函数时，即便 prob_pct = 100，该函数也不切分，
// 其余函数正常切分。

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

        [[target_func.rules]]
        func = "long_straight"
        pass = ["BasicBlockSplit"]
        exclude = true
    "#;

    let (ir, _logs) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", toml);

    let long_straight = func_region(&ir, "long_straight");
    assert!(
        !long_straight.contains("bbs.split"),
        "被 target_func 排除的函数不应切分:\n{long_straight}"
    );

    let loopy = func_region(&ir, "loopy");
    assert!(
        loopy.contains("bbs.split"),
        "未排除函数应正常切分:\n{loopy}"
    );
}
