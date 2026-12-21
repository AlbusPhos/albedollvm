// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/test_ir_imp_prefix_elf.rs

//
// 场景：ELF 目标上的字面量 `__imp_foo` 不得被当作 COFF 导入槽剥离；
// 保持原名后因未命中白名单而保留原声明，不生成解析桩。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [resolve_declare]
        enabled = true
        other_level = 1
        other_pct = 100
    "#;

    let (ir, logs) = common::run_opt("resolve_declare", "imp_prefix_elf.ll", "rd,verify", toml);

    assert!(
        logs.contains("符号 __imp_getenv 未列入系统 C ABI 白名单，跳过动态解析。"),
        "ELF 应保持 __imp_ 原名并命中白名单闸门，日志:\n{logs}"
    );
    assert!(
        logs.contains("白名单闸门拦截 1 个符号"),
        "白名单统计不匹配，日志:\n{logs}"
    );
    assert!(
        ir.contains("@__imp_getenv = external global ptr"),
        "__imp_ 前缀声明应保持不变:\n{ir}"
    );
    assert!(
        ir.contains("load ptr, ptr @__imp_getenv"),
        "load 应继续引用原声明:\n{ir}"
    );
    assert!(
        !ir.contains("@_llvm_resolve_"),
        "不应为未命中白名单的符号生成解析桩:\n{ir}"
    );
}
