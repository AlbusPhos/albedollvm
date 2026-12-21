// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/remove_leak/test_ir_non_i8_array.rs

//
// 场景：非 i8 的 ConstantDataArray（如 [4 x i32]、[2 x i16]）不能被当作字符串取字节，
// 否则会触发 LLVM 断言或写出与全局类型不匹配的初始化器。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [remove_leak]
        enabled = true
        enable_builtins = false

        [[remove_leak.rules]]
        name = "MatchEverything"
        min_len = 1
        regex = '.*'
    "#;

    let (ir, logs) = common::run_opt("remove_leak", "non_i8_array.ll", "rl,verify", toml);

    assert!(
        ir.contains("@table = internal constant [4 x i32] [i32 1769104729, i32 1818458221"),
        "非 i8 数组类型与内容必须保持不变：\n{ir}"
    );
    assert!(
        ir.contains("@shorts = internal constant [2 x i16] [i16 24946, i16 25955]"),
        "非 i8 数组类型与内容必须保持不变：\n{ir}"
    );
    assert!(
        ir.contains("@zero_buf = internal unnamed_addr constant [64 x i8] zeroinitializer"),
        "zeroinitializer 不能被当作字符串改写：\n{ir}"
    );
    assert!(
        ir.contains("@undef_buf = internal unnamed_addr constant [64 x i8] undef"),
        "undef 初始化器不能被当作字符串改写：\n{ir}"
    );
    assert!(!logs.contains("已清理"));
    assert!(logs.contains("当前模块没有需要清理的字符串。"));
}
