// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_indirect_redirect.rs

//
// 场景：`redirect_indirect = true` 时，仅被全局函数指针表引用的 panic 外部声明
// 会被重定向到内部终止桩，避免间接调用进入真实 panic 实现。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = true
        mode = "trap"
        redirect_indirect = true
    "#;

    let (ir, logs) = common::run_opt("rust_remove_panic", "indirect_only.ll", "rp,verify", toml);

    assert!(
        logs.contains("重定向 1 处间接引用"),
        "应重定向全局初始化器引用，日志:\n{logs}"
    );
    assert!(
        ir.contains("@panic_ptr = global ptr @albedollvm.panic_stub.0"),
        "全局初始化器应指向内部终止桩:\n{ir}"
    );
    assert!(
        ir.contains("define internal void @albedollvm.panic_stub.0()"),
        "应创建内部终止桩:\n{ir}"
    );
    assert!(
        ir.contains("call void @llvm.trap()"),
        "终止桩应调用 llvm.trap:\n{ir}"
    );
}
