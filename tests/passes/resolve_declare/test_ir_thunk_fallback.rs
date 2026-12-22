// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_ir_thunk_fallback.rs

//
// IR 样本与 rs2ir 目标固定为 x86_64-unknown-linux-gnu，仅在 Linux 上运行。

#![cfg(all(target_os = "linux", not(albedollvm_wsl2)))]

#[path = "../../common/mod.rs"]
mod common;

/// 提取某个函数定义所引用的属性组文本（`attributes #N = { ... }`）
fn attr_group_for(ir: &str, fn_name: &str) -> String {
    let define_line = ir
        .lines()
        .find(|line| line.starts_with("define") && line.contains(&format!("@{fn_name}(")))
        .unwrap_or_else(|| panic!("未找到 {fn_name} 的函数定义"));

    let group = define_line
        .split_whitespace()
        .find_map(|token| token.strip_prefix('#'))
        .unwrap_or_else(|| panic!("{fn_name} 未引用属性组: {define_line}"));

    ir.lines()
        .find(|line| {
            line.trim_start()
                .starts_with(&format!("attributes #{group} ="))
        })
        .unwrap_or_else(|| panic!("未找到属性组 #{group}"))
        .to_owned()
}

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        target = "x86_64-unknown-linux-gnu"

        [resolve_declare]
        enabled = true
        other_level = 1
        other_pct = 100
    "#;

    let (ir, logs) = common::run_opt("resolve_declare", "resolve.ll", "rd,verify", toml);

    assert!(
        logs.contains("发现 10 个外部声明"),
        "候选声明数量不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("原地跳板 4 个"),
        "跳板数量不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("彻底移除 6 个外部声明，保留 0 个声明"),
        "解析统计不匹配，日志:\n{logs}"
    );
    // 白名单闸门在 target_func / 抽样之前拦截：2 个 Mangled + 2 个非系统 C 符号
    assert!(
        logs.contains("白名单闸门拦截 4 个符号"),
        "白名单闸门统计不匹配，日志:\n{logs}"
    );
    assert!(
        logs.contains("符号 pure_lookup 未列入系统 C ABI 白名单"),
        "白名单应拦截非系统符号，日志:\n{logs}"
    );
    assert!(
        logs.contains("failure=PrintAndTrap"),
        "强导入应使用 PrintAndTrap 失败策略，日志:\n{logs}"
    );
    assert!(
        logs.contains("failure=ReturnNull"),
        "extern_weak 弱导入应使用 ReturnNull 失败策略，日志:\n{logs}"
    );

    // 白名单内的普通非变参强符号函数：原地改写为 internal 跳板
    assert!(ir.contains("define internal ptr @malloc("));
    assert!(ir.contains("define internal void @free("));
    assert!(ir.contains("define internal ptr @getenv("));
    assert!(ir.contains("define internal ptr @atoi("));
    assert!(!ir.contains("declare ptr @malloc("));
    assert!(!ir.contains("declare void @free("));
    assert!(!ir.contains("declare ptr @getenv("));
    assert!(!ir.contains("declare ptr @atoi("));

    // 失败语义已收敛到解析桩（PrintAndTrap），跳板直接 tail call 解析结果，
    // 不再自行判空或插入 llvm.trap。
    assert!(
        !ir.contains("icmp ne ptr %sym_ptr, null"),
        "强符号跳板不应再自行判空:\n{ir}"
    );
    assert!(
        !ir.contains("llvm.trap"),
        "强符号跳板不应再生成 llvm.trap:\n{ir}"
    );
    assert!(
        ir.contains("call ptr @_llvm_resolve_"),
        "跳板应调用解析桩:\n{ir}"
    );
    assert!(
        ir.contains("tail call ptr %sym_ptr("),
        "跳板应直接 tail call 解析结果:\n{ir}"
    );

    // 调用点 / PHI / 全局函数指针表均无需改动，直接指向 internal 跳板
    assert!(ir.contains("call ptr @malloc(i64 16)"));
    assert!(ir.contains("phi ptr [ @malloc, %left ], [ @free, %right ]"));
    assert!(ir.contains("@keep_table = global [1 x ptr] [ptr @getenv]"));

    // 跳板必须剥离 nocallback / 内存效应 / speculatable 等失效属性
    let pure_attrs = attr_group_for(&ir, "atoi");
    for forbidden in [
        "nocallback",
        "memory(",
        "speculatable",
        "willreturn",
        "nosync",
        "builtin",
    ] {
        assert!(
            !pure_attrs.contains(forbidden),
            "跳板定义不应保留 {forbidden}: {pure_attrs}"
        );
    }
    assert!(
        pure_attrs.contains("nounwind") && pure_attrs.contains("uwtable"),
        "安全属性应被保留: {pure_attrs}"
    );

    // 变参函数 / 弱符号 / returns_twice / 自定义 section / 全局数据：
    // 走指令级替换兜底
    assert!(!ir.contains("declare i32 @printf("));
    assert!(!ir.contains("declare extern_weak ptr @pthread_atfork("));
    assert!(!ir.contains("declare ptr @setjmp("));
    assert!(!ir.contains("declare ptr @strdup("));
    assert!(ir.contains("call i32 (ptr, ...) %sym_ptr(ptr null)"));
    assert!(!ir.contains("@environ = external global ptr"));
    assert!(!ir.contains("@stdout = external global ptr"));

    // 固定安全策略：dso_local 与 hidden 可见性声明不做动态解析
    assert!(ir.contains("declare dso_local ptr @calloc("));
    assert!(ir.contains("declare hidden ptr @realloc("));

    // 白名单闸门：Mangled 声明与非系统 C 符号保持原导入
    assert!(ir.contains("declare void @_RNvNtCs1234_4core3ptr13drop_in_place("));
    assert!(ir.contains("declare ptr @_ZN9dso_local3fooEv("));
    assert!(ir.contains("declare ptr @my_dso_local_fn("));
    assert!(ir.contains("declare ptr @pure_lookup("));

    // 解析桩函数应已内化并出现在模块中
    assert!(ir.contains("@_llvm_resolve_"));
}
