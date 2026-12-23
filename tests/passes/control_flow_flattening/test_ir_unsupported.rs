// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_unsupported.rs

//
// 场景：入口 inalloca、非 entry 块 alloca（逃逸且含 lifetime 结构约束）、
// llvm.localescape、returns_twice 调用（含 GlobalAlias 链）、coro intrinsic、
// presplitcoroutine 与不支持栈槽降级的 target extension 结果类型应整函数跳过；
// 入口动态 alloca、块内局部 x86_amx 值、无使用者 PHI 应正常平坦化。

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("@{name}(");
    let at = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("IR 中找不到函数 {name}:\n{ir}"));
    let start = ir[..at].rfind("\ndefine ").map_or(0, |i| i + 1);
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
        dispatch = "splitmix64"
    "#;

    let (ir, logs) = common::run_opt(
        "control_flow_flattening",
        "cff_unsupported.ll",
        "cff,verify",
        toml,
    );
    assert!(logs.contains("inalloca"), "logs:\n{logs}");
    assert!(logs.contains("非 entry 块"), "logs:\n{logs}");
    assert!(logs.contains("llvm.localescape"), "logs:\n{logs}");
    assert!(logs.contains("returns_twice 调用点"), "logs:\n{logs}");
    assert!(logs.contains("llvm.coro.resume"), "logs:\n{logs}");
    assert!(logs.contains("presplitcoroutine"), "logs:\n{logs}");
    assert!(
        logs.contains("不支持栈槽降级的指令结果类型"),
        "应输出 target extension 类型跳过日志:\n{logs}"
    );
    assert!(
        logs.contains("alias_rt_caller 跳过") && logs.contains("returns_twice 调用点"),
        "应输出 alias returns_twice 跳过日志:\n{logs}"
    );

    for skipped in [
        "inalloca_fn",
        "non_entry_alloca_lifetime",
        "local_escape",
        "returns_twice_caller",
        "coro_call",
        "presplit_fn",
        "amx_value",
        "amx_aggregate",
        "alias_rt_impl",
        "alias_rt_caller",
    ] {
        let region = func_region(&ir, skipped);
        assert!(
            !region.contains("cff.loopEntry"),
            "{skipped} 不应被平坦化:\n{region}"
        );
    }

    for flattened in ["dyn_alloca_cross", "amx_local"] {
        let region = func_region(&ir, flattened);
        assert!(
            region.contains("cff.loopEntry"),
            "{flattened} 应被平坦化:\n{region}"
        );
    }

    let dead_phi = func_region(&ir, "dead_phi");
    assert!(
        dead_phi.contains("cff.loopEntry"),
        "无使用者 PHI 函数应正常平坦化:\n{dead_phi}"
    );
    assert!(
        !dead_phi.contains("phi i32"),
        "无使用者 PHI 应被清理:\n{dead_phi}"
    );

    let normal = func_region(&ir, "normal");
    assert!(
        normal.contains("cff.loopEntry"),
        "普通函数应正常平坦化:\n{normal}"
    );
}
