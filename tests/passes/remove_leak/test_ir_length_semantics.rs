// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_ir_length_semantics.rs

//
// 场景：min_len / max_len 约束正则匹配跨度而非整串长度。
// - 内置短模式在短串中按匹配跨度命中；位于超 1024 字节长串中的路径仍按跨度命中；
// - 自定义规则中超过 max_len 的贪婪匹配回退到同起点的更短匹配（窗口外尾部保持原样），
//   落在区间内的匹配被擦除；
// - 子串预筛只收紧整串长度快筛，不得抬高用户 min_len 而丢弃子串之外的短匹配。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [remove_leak]
        enabled = true
        enable_builtins = true

        [[remove_leak.rules]]
        name = "BoundedMatch"
        min_len = 5
        max_len = 10
        substrings = ["XTOKEN"]
        regex = 'XTOKEN[0-9]*'

        [[remove_leak.rules]]
        name = "PrefilterNotMinLen"
        min_len = 3
        max_len = 10
        substrings = ["PREF"]
        regex = 'PREF|ab[0-9]'
    "#;

    let (ir, logs) = common::run_opt("remove_leak", "length_semantics.ll", "rl,verify", toml);

    assert!(
        logs.contains("已清理 7 个敏感字符串常量。"),
        "期望 7 个全局被清理，日志：\n{logs}"
    );
    assert!(!ir.contains(".llvm."));
    assert!(!ir.contains("punycode{}"));
    assert!(!ir.contains("Tokio "));
    assert!(!ir.contains("src/very/long/path.rs"));
    assert!(!ir.contains("ab1"), "短于预筛子串的匹配也必须擦除：\n{ir}");
    let ok_token_line = ir
        .lines()
        .find(|line| line.contains("@ok_token ="))
        .expect("应保留 @ok_token 全局变量");
    assert!(
        !ok_token_line.contains("XTOKEN"),
        "区间内的匹配应被擦除：{ok_token_line}"
    );
    let too_long_line = ir
        .lines()
        .find(|line| line.contains("@too_long_token ="))
        .expect("应保留 @too_long_token 全局变量");
    assert!(
        !too_long_line.contains("XTOKEN"),
        "超长贪婪匹配应回退到同起点的更短匹配：{too_long_line}"
    );
    assert!(
        too_long_line.contains("567890"),
        "max_len 窗口之外的尾部必须保持不变：{too_long_line}"
    );
    assert!(
        ir.contains("@short_llvm = private unnamed_addr constant [7 x i8]"),
        "擦除后长度保持不变：\n{ir}"
    );
    assert!(ir.contains("@long_src = private unnamed_addr constant [1101 x i8]"));
}
