// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

// tests/passes/basic_block_split/test_cargo_stress.rs
//
// 场景：压测——挂载 `bbs` 编译并运行公共压测样例，全部检查项必须通过。
//
// 只用 target_func 规则把样例自身工程的函数设为强制目标，prob_pct 与
// mandatory_blocks 均归零：依赖 crate 全量 Abstain 且不强制，借此验证
// “无切分时不链接谓词桩”的短路路径，并避免全依赖切分把构建时间打爆。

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
        prob_pct = 0
        mandatory_blocks = 0

        [[target_func.rules]]
        path = ["poj_cargo"]
        pass = ["BasicBlockSplit"]
        exclude = false
    "#;

    let bin_path = common::build_stress_sample(common::StressOptions {
        suite_tag: "bbs",
        passes: "bbs",
        custom_toml: Some(toml),
        ..Default::default()
    });
    common::run_stress_sample(&bin_path);
}
