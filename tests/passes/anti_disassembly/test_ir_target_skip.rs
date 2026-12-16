// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/anti_disassembly/test_ir_target_skip.rs

// 注入效果断言依赖 x86 系目标模板，仅在 x86 / x86_64 宿主运行。
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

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
        target = "x86_64-unknown-linux-gnu"

        [anti_disassembly]
        enabled = true
        other_pct = 100
        insert_count_max = 0
        insert_pct = 100

        [[target_func.rules]]
        func = "excluded_fn"
        passes = { anti_disassembly = {} }
        exclude = true
    "#;

    let (ir, logs) = common::run_opt("anti_disassembly", "anti.ll", "ad,verify", toml);
    let excluded = func_region(&ir, "excluded_fn");
    assert!(
        !excluded.contains("asm sideeffect"),
        "排除函数不应注入:\n{excluded}"
    );
    let target = func_region(&ir, "target_fn");
    assert!(
        target.contains("asm sideeffect"),
        "未排除函数应正常注入:\n{target}"
    );
    let musttail = func_region(&ir, "musttail_fn");
    assert!(
        musttail.contains("asm sideeffect"),
        "musttail 入口函数应正常注入:\n{musttail}"
    );
    assert!(
        logs.contains(
            "入口块不满足 anti-disassembly 注入安全条件，已跳过整函数（原因：indirectbr）"
        ),
        "入口块不安全时应跳过整函数并记录具体原因:\n{logs}"
    );
    let indirectbr = func_region(&ir, "indirectbr_fn");
    assert!(
        !indirectbr.contains("asm sideeffect"),
        "indirectbr 入口不安全的函数不应降级为中间注入:\n{indirectbr}"
    );
}
