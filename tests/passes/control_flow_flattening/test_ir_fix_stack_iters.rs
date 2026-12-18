// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_fix_stack_iters.rs

//
// 场景：max_fix_stack_iters = 1 时应能完成单轮 SSA 降级并正常平坦化，
// 不再因收敛校验额外消耗一轮而误报未收敛或留下部分改写。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i32 @{name}(");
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
        allocator = "talc"

        [control_flow_flattening]
        enabled = true
        other_pct = 100
        max_fix_stack_iters = 1
        dispatch = "splitmix64"
    "#;

    let (ir, logs) = common::run_opt("control_flow_flattening", "cff.ll", "cff,verify", toml);
    assert!(
        !logs.contains("未收敛"),
        "max_fix_stack_iters = 1 不应误报未收敛:\n{logs}"
    );
    assert!(logs.contains("平坦化 loopy"), "logs:\n{logs}");
    assert!(logs.contains("平坦化 choose"), "logs:\n{logs}");
    for name in ["loopy", "choose"] {
        let region = func_region(&ir, name);
        assert!(
            region.contains("cff.loopEntry"),
            "{name} 应被平坦化:\n{region}"
        );
    }
}
