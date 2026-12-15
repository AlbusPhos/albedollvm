// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/instruction_substitute/test_ir_substitute.rs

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

fn func_region_i64<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("define i64 @{name}(");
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
        [instruction_substitute]
        enabled = true
        other_pct = 100
        inst_pct = 100
        const_pct = 100
        min_bitwidth = 8
        add_orand_weight = 0
        sub_vianeg_weight = 0
        xor_addsuband_weight = 0
        and_demorgan_weight = 0
        or_demorgan_weight = 0
    "#;

    let (ir, logs) = common::run_opt("instruction_substitute", "substitute.ll", "is,verify", toml);
    assert!(logs.contains("InstructionSubst"), "logs:\n{logs}");
    assert!(logs.contains("完成指令替换"), "logs:\n{logs}");
    assert!(logs.contains("指令替换完成"), "logs:\n{logs}");

    let arith = func_region(&ir, "arith");
    assert!(arith.contains("is.add.xor"), "add 应走 AddXorAnd:\n{arith}");
    assert!(arith.contains("is.add.shl"), "add 应生成左移:\n{arith}");
    assert!(
        arith.contains("is.sub.nota"),
        "sub 应走 SubXorAndNot:\n{arith}"
    );
    assert!(
        arith.contains("is.xor.or"),
        "xor 应走 XorOrSubAnd:\n{arith}"
    );
    assert!(
        arith.contains("is.and.or"),
        "and 应走 AndOrSubXor:\n{arith}"
    );
    assert!(arith.contains("is.or.and"), "or 应走 OrAndAddXor:\n{arith}");
    assert!(arith.contains("is.icmp.xor"), "icmp eq/ne 应改写:\n{arith}");
    assert!(arith.contains("is.c."), "常量操作数应被分裂:\n{arith}");

    let const_user = func_region_i64(&ir, "const_user");
    let load_count = const_user
        .matches("load volatile i64, ptr @__is_noise_pool")
        .count();
    assert_eq!(
        load_count, 2,
        "函数级共享噪音对应只含两次 volatile load:\n{const_user}"
    );
    assert!(
        ir.contains("@__is_noise_pool = internal global i64"),
        "应创建模块级 internal 噪音池:\n{ir}"
    );
    assert!(ir.contains("align 8"), "噪音池应对齐 8 字节:\n{ir}");

    let naked = func_region(&ir, "naked_fn");
    assert!(!naked.contains("is."), "naked 函数不应被替换:\n{naked}");
    assert!(
        ir.contains("declare i32 @sink(i32)"),
        "声明函数不应被改写:\n{ir}"
    );
}
