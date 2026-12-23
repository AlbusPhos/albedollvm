// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_ir_affine.rs

#[path = "../../common/mod.rs"]
mod common;

fn func_region<'a>(ir: &'a str, header: &str, name: &str) -> &'a str {
    let marker = format!("define {header} @{name}(");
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
        [affine_encoding]
        enabled = true
        other_pct = 100
        skip_total_insts = 20000
        max_replaced_insts = 4096
        encode_pct = 100
        rekey_pct = 100
    "#;

    let (ir, logs) = common::run_opt("affine_encoding", "affine.ll", "ae,verify", toml);
    assert!(logs.contains("AffineEncoding"), "logs:\n{logs}");
    assert!(logs.contains("完成仿射编码"), "logs:\n{logs}");
    assert!(logs.contains("仿射编码完成"), "logs:\n{logs}");

    let arith = func_region(&ir, "i32", "arith");
    assert!(arith.contains("ae.addsub."), "add/sub 应编码:\n{arith}");
    assert!(
        arith.contains("ae.mulc.") || arith.contains("ae.mul."),
        "乘法应编码:\n{arith}"
    );
    assert!(arith.contains("ae.not."), "not 应编码:\n{arith}");
    assert!(ir.contains("ae.dec."), "边界/PHI 应生成解码:\n{ir}");

    let trunc_flow = func_region(&ir, "i32", "trunc_flow");
    assert!(
        trunc_flow.contains("ae."),
        "trunc/比较应进入编码流程:\n{trunc_flow}"
    );

    let boundary = func_region(&ir, "i32", "boundary");
    assert!(
        boundary.contains("ae.dec."),
        "位运算边界应解码:\n{boundary}"
    );
    assert!(
        boundary.contains("and i32"),
        "位运算本体应保持:\n{boundary}"
    );

    let phi_loop = func_region(&ir, "i32", "phi_loop");
    assert!(phi_loop.contains("phi i32"), "PHI 应保持明文:\n{phi_loop}");
    assert!(phi_loop.contains("ae."), "循环算术应编码/解码:\n{phi_loop}");

    let gated = func_region(&ir, "i32", "gated_ops");
    // 输出密钥 b 可能随机为 0，此时编码域加法就是编码操作数的普通 add，
    // 线性表达式的唯一结果会被重命名为原指令名，不再包含 `ae.addsub` 字样。
    assert!(
        gated.contains("ae.") && !gated.contains("add i4 %a, %b"),
        "i4 加法应被编码:\n{gated}"
    );
    assert!(
        gated.contains("%vadd = add <2 x i32>"),
        "向量加法不应被编码:\n{gated}"
    );
    assert!(
        gated.contains("%ult = icmp ult i32 %x, %y"),
        "非 eq/ne 比较不应在编码域改写:\n{gated}"
    );

    let naked = func_region(&ir, "i32", "naked_fn");
    assert!(!naked.contains("ae."), "naked 函数不应被编码:\n{naked}");

    assert!(
        ir.contains("declare i32 @sink(i32)"),
        "声明函数不应被改写:\n{ir}"
    );
}
