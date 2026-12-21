// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_callconv.rs

//
// 场景：原 panic 调用点带非 C 调用约定（fastcc）时，替换出的终止调用
// 必须使用被调函数（llvm.trap）的调用约定，避免 ABI 不匹配。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = true
        mode = "trap"
    "#;

    let (ir, logs) = common::run_opt("rust_remove_panic", "fastcc_call.ll", "rp,verify", toml);

    assert!(logs.contains("阻断了 1 处 panic 调用"));
    assert!(
        ir.contains("call void @llvm.trap()"),
        "终止调用应使用默认 C 调用约定：\n{ir}"
    );
    assert!(
        !ir.contains("call fastcc void @llvm.trap()"),
        "终止调用不得沿用原 fastcc 约定：\n{ir}"
    );
}
