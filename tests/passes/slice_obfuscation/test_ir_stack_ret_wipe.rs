// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_stack_ret_wipe.rs

//
// 场景：栈模式在父函数每个 `ret` 前插入 volatile memset 擦除栈缓冲区，
// 覆盖多条返回路径与 GEP 派生读取（GEP 用户延迟到父函数 `ret` 前统一擦除）。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i8 @{name}(");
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

        [slice_obfuscation]
        enabled = true
        other_pct = 0
        other_level = 1

        [[slice_obfuscation.rules]]
        name = "StackRetWipe"
        min_len = 8
        max_len = 32
        substr = ["sk-live-"]
        level = 0
    "#;

    let (ir, logs) = common::run_opt("slice_obfuscation", "stack_ret_wipe.ll", "so,verify", toml);

    assert!(
        logs.contains("发现 2 个待混淆常量数组"),
        "候选数量不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("成功替换 3 处指令引用"),
        "替换统计不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("其中 2 个计划启用非 Lazy 栈解密"),
        "两个常量均应使用栈模式，日志:\n{logs}"
    );
    assert!(!ir.contains("sk-live-"), "明文常量应被抹除：\n{ir}");

    let branch_body = func_region(&ir, "branch_read");
    assert!(
        branch_body.contains("= alloca [16 x i8]"),
        "branch_read 应分配栈缓冲区：\n{branch_body}"
    );
    assert!(
        branch_body
            .matches("call void @llvm.memset.p0.i64(")
            .count()
            >= 2,
        "两条返回路径均应在 ret 前清零栈缓冲区：\n{branch_body}"
    );

    let gep_body = func_region(&ir, "gep_read");
    assert!(
        gep_body.contains("= alloca [16 x i8]"),
        "gep_read 应分配栈缓冲区：\n{gep_body}"
    );
    assert!(
        gep_body.contains("call void @llvm.memset.p0.i64("),
        "GEP 派生读取的栈缓冲区也应在 ret 前清零：\n{gep_body}"
    );

    fn assert_ret_blocks_have_volatile_wipe(body: &str, ir: &str) {
        let mut block_has_wipe = false;
        for line in body.lines() {
            let trimmed = line.trim();
            if trimmed.ends_with(':') && !trimmed.contains(' ') {
                block_has_wipe = false;
                continue;
            }
            if trimmed.contains("call void @llvm.memset.p0.i64(") && trimmed.contains("i1 true") {
                block_has_wipe = true;
            }
            if trimmed.starts_with("ret i8 ") {
                assert!(block_has_wipe, "返回块缺少 volatile memset 擦除：\n{ir}");
            }
        }
    }
    assert_ret_blocks_have_volatile_wipe(branch_body, &ir);
    assert_ret_blocks_have_volatile_wipe(gep_body, &ir);
}
