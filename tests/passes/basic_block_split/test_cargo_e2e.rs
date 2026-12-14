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
// 场景：效果验证——真实 Cargo 工程在 bbs 下编译并运行，
// 直块/循环/match/递归的语义自检全部通过。
//
// 只用 target_func 把 atest 自身设为强制目标（prob_pct 与 mandatory_blocks
// 归零）：与本项目其它 Pass 的 e2e 策略一致，不把 std/core 等依赖纳入；
// 全量 prob_pct=100 作用于 build-std 的各 crate 时，macOS 上实测会因谓词桩
// 链入早期模块而在启动期崩溃。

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
        pred_level = "mixed"

        [[target_func.rules]]
        path = ["atest"]
        pass = ["BasicBlockSplit"]
        exclude = false
    "#;

    let bin_path = common::build_demo_atest("basic_block_split", "bbs", "bbs", Some(toml));
    common::run_demo(&bin_path, &[]);
}
