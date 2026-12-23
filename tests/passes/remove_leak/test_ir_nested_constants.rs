// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_ir_nested_constants.rs
//
// 场景：嵌套 ConstantStruct/ConstantArray、ASCII 可映射的 UTF-16/32 宽字符串、
// 指令内联常量都会被递归擦除；含非 ASCII 元素的宽数组保持原样。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [remove_leak]
        enabled = true
        enable_builtins = true
    "#;

    let (ir, logs) = common::run_opt("remove_leak", "nested_constants.ll", "rl,verify", toml);

    assert!(
        logs.contains("已清理 3 个敏感字符串常量。"),
        "期望 3 个全局被清理，日志：\n{logs}"
    );
    assert!(
        logs.contains("已清理 1 处指令内联敏感常量。"),
        "期望 1 处指令内联常量被清理，日志：\n{logs}"
    );

    let nested_line = ir
        .lines()
        .find(|line| line.contains("@nested ="))
        .expect("应保留 @nested 全局");
    assert!(
        !nested_line.contains("src/"),
        "嵌套结构体中的所有路径都应被擦除：{nested_line}"
    );
    assert!(
        nested_line.contains("i32 7"),
        "非字符串字段必须保持不变：{nested_line}"
    );

    for name in ["@wide16 =", "@wide32 ="] {
        let line = ir
            .lines()
            .find(|line| line.contains(name))
            .unwrap_or_else(|| panic!("应保留 {name} 全局：\n{ir}"));
        assert!(
            !line.contains("i16 115, i16 114, i16 99, i16 47")
                && !line.contains("i32 115, i32 114, i32 99, i32 47"),
            "{name} 的 ASCII 低字节序列应被擦除：{line}"
        );
    }

    assert!(
        ir.contains(
            "@wide_unicode = internal constant [4 x i16] [i16 115, i16 114, i16 99, i16 20013]"
        ),
        "含非 ASCII 元素的宽数组必须保持原样：\n{ir}"
    );
    assert!(
        !ir.contains("src/inline/z.rs"),
        "指令内联常量应被擦除：\n{ir}"
    );
}
