// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/rust_remove_panic/test_ir_slice_fail.rs

//
// 场景：`core::slice::index::slice_error_fail` 等 `slice*_fail` 入口应通过
// `is_panic_related` 前置过滤并被实际清空，而不是只通过直接调用它的入口匹配函数。

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_remove_panic]
        enabled = true
        mode = "trap"
    "#;

    let (ir, logs) = common::run_opt("rust_remove_panic", "slice_fail.ll", "rp,verify", toml);

    assert!(
        logs.contains("成功清空 1 个 panic 函数实现"),
        "slice_error_fail 应被识别并清空:\n{logs}"
    );
    assert!(
        logs.contains("阻断了 1 处 panic 调用"),
        "调用 slice_error_fail 的直接调用点应被阻断:\n{logs}"
    );
    assert!(
        ir.contains("call void @llvm.trap()"),
        "调用点应改写为终止调用:\n{ir}"
    );
    assert!(
        !ir.contains("call void @\"core::slice::index::slice_error_fail\"()"),
        "调用点不应再直接调用原函数:\n{ir}"
    );
    assert!(
        !ir.contains("define void @\"core::slice::index::slice_error_fail\"()"),
        "已清空且无引用的内部 panic 函数应被 globaldce 清理:\n{ir}"
    );
}
