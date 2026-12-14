// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

// tests/passes/basic_block_split/test_cargo_e2e.rs
//
// 场景：效果验证——真实 Cargo 工程在 bbs 全量启用下编译并运行，
// 直块/循环/match/递归的语义自检全部通过。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [basic_block_split]
        enabled = true
        prob_pct = 100
        pred_level = "mixed"
    "#;

    let bin_path = common::build_demo_atest("basic_block_split", "bbs", "bbs", Some(toml));
    common::run_demo(&bin_path, &[]);
}
