// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_cross_target.rs

//
// 场景：rs2ir 按当前工具链 target（默认宿主）编译，而宿主模块 triple 不同，
// 链接前必须拒绝不匹配的生成模块并保持 IR 不变，而不是强改 triple 产出错误布局。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"

        [slice_obfuscation]
        enabled = true
        other_pct = 0
        other_level = 1

        [[slice_obfuscation.rules]]
        name = "CrossTargetSecret"
        min_len = 8
        max_len = 32
        substr = ["sk-live-"]
        level = 0
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "cross_target.ll", "so,verify", toml);

    assert!(
        logs.contains("不一致，已跳过链接"),
        "应因 triple 不一致拒绝链接，日志：\n{logs}"
    );
    assert!(
        logs.contains("链接混淆 IR 到宿主模块失败"),
        "应输出链接失败日志：\n{logs}"
    );
    assert!(
        ir.contains("sk-live-0123456"),
        "目标不一致时不得改写常量，输出：\n{ir}"
    );
    assert!(!ir.contains("_llvm_bytes_"));
}
