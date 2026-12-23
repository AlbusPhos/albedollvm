// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_stack_call_safety.rs

//
// 场景：栈模式调用安全判定——声明的 `llvm.memcpy.*` 参数可安全栈解密；
// 不捕获缓冲区指针的 operand bundle 允许栈模式；
// `musttail` 调用本身仍拒绝栈模式，但不影响函数内其它无关候选的栈解密。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define void @{name}(");
    let start = ir.find(&marker).or_else(|| {
        let marker = format!("define i8 @{name}(");
        ir.find(&marker)
    });
    let start = start.unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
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
        name = "StackCallSafety"
        min_len = 8
        max_len = 32
        substr = ["sk-live-"]
        level = 0
    "#;

    let (ir, logs) = common::run_opt(
        "slice_obfuscation",
        "stack_call_safety.ll",
        "so,verify",
        toml,
    );

    assert!(
        logs.contains("发现 4 个待混淆常量数组"),
        "候选数量不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("其中 3 个计划启用非 Lazy 栈解密"),
        "memcpy、非捕获 bundle 与无关 musttail 候选应通过栈模式初筛，日志:\n{logs}"
    );
    assert!(
        logs.contains("成功替换 4 处指令引用"),
        "替换统计不匹配，日志:\n{logs}"
    );
    assert!(!ir.contains("sk-live-"), "明文常量应全部被抹除：\n{ir}");

    let memcpy_body = func_region(&ir, "use_memcpy");
    assert!(
        memcpy_body.contains("= alloca [16 x i8]"),
        "声明式 llvm.memcpy.* 参数应允许栈模式：\n{memcpy_body}"
    );
    assert!(
        memcpy_body.contains("call void @llvm.memset.p0.i64("),
        "栈缓冲区应在返回前被清零：\n{memcpy_body}"
    );

    let bundle_body = func_region(&ir, "use_bundle");
    assert!(
        bundle_body.contains(r#"[ "deopt""#),
        "operand bundle 应保留：\n{bundle_body}"
    );
    assert!(
        bundle_body.contains("= alloca ["),
        "不捕获缓冲区指针的 operand bundle 不应阻止栈模式：\n{bundle_body}"
    );

    let musttail_body = func_region(&ir, "use_musttail");
    assert!(
        musttail_body.contains("musttail call i8 @sink_nocapture("),
        "musttail 调用应保留：\n{musttail_body}"
    );
    assert!(
        !musttail_body.contains("= alloca ["),
        "musttail 调用必须回退 Lazy 而非栈模式：\n{musttail_body}"
    );

    let unrelated_body = func_region(&ir, "use_unrelated_musttail");
    assert!(
        unrelated_body.contains("musttail call i8 @sink_nocapture("),
        "无关 musttail 调用应保留：\n{unrelated_body}"
    );
    assert!(
        unrelated_body.contains("= alloca ["),
        "无关 musttail 调用不应阻止该候选使用栈模式：\n{unrelated_body}"
    );
    // 不能紧邻 musttail 与 ret 插入擦除，因此该 ret 前跳过收尾 memset。
    let tail_pos = unrelated_body
        .find("%r = musttail call")
        .expect("musttail 调用应保留");
    let ret_pos = unrelated_body[tail_pos..]
        .find("ret i8 %r")
        .expect("ret 应保留");
    assert!(
        !unrelated_body[tail_pos..tail_pos + ret_pos].contains("memset"),
        "musttail 与 ret 之间不得插入 memset：\n{unrelated_body}"
    );
}
