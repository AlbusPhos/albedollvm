// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_ir_abi_sensitive_args.rs

//
// 场景：byval / inalloca / sret / preallocated 实参即使带 captures(none)，
// 也不能走栈模式（调用后 memset 会清掉 sret 结果），Lazy 路径也不能把实参换成堆指针。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [slice_obfuscation]
        enabled = true
        stack_budget = 4096
        other_pct = 100
        other_level = 2
    "#;

    let (ir, logs) = common::run_opt(
        "slice_obfuscation",
        "abi_sensitive_args.ll",
        "so,verify",
        toml,
    );

    assert!(
        logs.contains("存在 byval/inalloca/sret/preallocated 实参"),
        "ABI 敏感实参应整段跳过，日志：\n{logs}"
    );
    assert_eq!(
        logs.matches("存在 byval/inalloca/sret/preallocated 实参")
            .count(),
        4,
        "四条 ABI 敏感常量都应跳过，日志：\n{logs}"
    );
    for needle in [
        "sk-live-sret000",
        "sk-live-inalloc",
        "sk-live-byval00",
        "sk-live-preallo",
        "sret(%struct.S)",
        "inalloca(%struct.S)",
        "byval(%struct.S)",
        "preallocated(%struct.S)",
        "@sret_secret",
        "@inalloca_secret",
        "@byval_secret",
        "@prealloc_secret",
    ] {
        assert!(ir.contains(needle), "应保留 `{needle}`：\n{ir}");
    }
    for (func, global) in [
        ("@fill_sret", "@sret_secret"),
        ("@eat_inalloca", "@inalloca_secret"),
        ("@eat_byval", "@byval_secret"),
        ("@eat_prealloc", "@prealloc_secret"),
    ] {
        assert!(
            ir.lines()
                .any(|line| line.contains("call ") && line.contains(func) && line.contains(global)),
            "调用 {func} 的实参必须仍是 {global}，不能换成堆指针：\n{ir}"
        );
    }
    assert!(
        !ir.lines().any(|line| line.contains("= alloca ")) && !ir.contains("llvm.memset"),
        "sret/byval/inalloca/preallocated 不得进入栈解密并在调用后清零：\n{ir}"
    );
}
