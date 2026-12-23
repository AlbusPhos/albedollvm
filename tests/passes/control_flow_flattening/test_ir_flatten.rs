// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/control_flow_flattening/test_ir_flatten.rs

//
// 场景：强制 Xoshiro 生成器，loopy/choose/eh_func 被平坦化并链接栈上 PRNG helper；
// PHI 降级为栈槽，switch 终结符被改写，EH 岛保持 invoke/landingpad/resume 原样，
// 单块函数被跳过，全程 verify 通过。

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
        dispatch = "xoshiro"
    "#;

    let (ir, logs) = common::run_opt("control_flow_flattening", "cff.ll", "cff,verify", toml);
    assert!(logs.contains("ControlFlowFlattening"), "logs:\n{logs}");
    assert!(logs.contains("完成"), "应输出汇总日志:\n{logs}");
    assert!(
        logs.contains("Xoshiro256PlusPlus"),
        "应使用 Xoshiro helper:\n{logs}"
    );
    assert!(
        ir.contains("_llvm_cff_xoshiro_init"),
        "应链接 init helper:\n{ir}"
    );
    assert!(
        ir.contains("_llvm_cff_xoshiro_peek"),
        "应链接 peek helper:\n{ir}"
    );
    assert!(
        ir.contains("_llvm_cff_xoshiro_consume"),
        "应链接 consume helper:\n{ir}"
    );

    let loopy = func_region(&ir, "loopy");
    assert!(
        loopy.contains("cff.loopEntry"),
        "loopy 应包含分发器入口:\n{loopy}"
    );
    assert!(
        loopy.contains("cff.loopEnd"),
        "loopy 应包含分发器回边:\n{loopy}"
    );
    assert!(
        loopy.contains("cff.swVar"),
        "loopy 应包含状态变量栈槽:\n{loopy}"
    );
    assert!(
        loopy.contains("_llvm_cff_xoshiro_peek"),
        "loopy 应调用 peek:\n{loopy}"
    );
    assert!(
        loopy.contains("_llvm_cff_xoshiro_consume"),
        "loopy 应调用 consume:\n{loopy}"
    );
    assert!(!loopy.contains("phi i32"), "PHI 应已降级:\n{loopy}");
    assert!(
        loopy.contains("switch i32"),
        "loopy 应生成分发 switch:\n{loopy}"
    );
    assert!(
        loopy.contains("cff.decoyTrap"),
        "loopy 应生成诱饵块:\n{loopy}"
    );

    let choose = func_region(&ir, "choose");
    assert!(
        choose.contains("cff.loopEntry"),
        "choose 应被平坦化:\n{choose}"
    );
    assert!(
        choose.contains("cff.sw.next"),
        "原生 switch 应被改写为 select 链:\n{choose}"
    );
    assert!(
        !choose.contains("phi i32"),
        "choose 的 join PHI 应已降级:\n{choose}"
    );

    let small = func_region(&ir, "small");
    assert!(
        !small.contains("cff.loopEntry"),
        "单块函数不应被平坦化:\n{small}"
    );

    let eh = func_region(&ir, "eh_func");
    assert!(eh.contains("cff.loopEntry"), "EH 函数应被平坦化:\n{eh}");
    assert!(
        eh.contains("cff.invoke.bridge"),
        "invoke 正常边应有桥接:\n{eh}"
    );
    assert!(eh.contains("invoke i32 @sink"), "invoke 应保留:\n{eh}");
    assert!(
        eh.contains("landingpad { ptr, i32 }"),
        "landingpad 应保留:\n{eh}"
    );
    assert!(eh.contains("resume { ptr, i32 }"), "resume 应保留:\n{eh}");
}
