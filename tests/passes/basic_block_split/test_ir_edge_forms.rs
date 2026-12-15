// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// License, v. 2.0. If a copy of the Mozilla Public
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

// tests/passes/basic_block_split/test_ir_edge_forms.rs
//
// 场景：边界 IR 形态在切分下保持合法（全程 verify）：
// - switch_phi：多前驱 PHI 的 switch 分发块被切分，PHI 保持完整；
// - constexpr_fn：操作数含 ConstantExpr（GEP 常量表达式）的块被切分；
// - varargs_fn：变参函数（含 va_arg）被切分；
// - comdat_fn：comdat 函数被切分且组归属保留；
// - musttail_fn：含 musttail 调用的块按块门控不切分；
// - empty_fn：仅终结符的空函数不切分、不崩溃。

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

        [basic_block_split]
        enabled = true
        other_pct = 100
    "#;

    let (ir, _logs) = common::run_opt("basic_block_split", "bbs.ll", "bbs,verify", toml);

    let switch_phi = func_region(&ir, "switch_phi");
    assert!(
        switch_phi.contains("bbs.split"),
        "switch_phi 入口块应被切分:\n{switch_phi}"
    );
    assert!(
        switch_phi.contains("phi i32"),
        "多前驱 PHI 应保留:\n{switch_phi}"
    );

    let constexpr_fn = func_region(&ir, "constexpr_fn");
    assert!(
        constexpr_fn.contains("bbs.split"),
        "含 ConstantExpr 操作数的块应可切分:\n{constexpr_fn}"
    );

    let varargs_fn = func_region(&ir, "varargs_fn");
    assert!(
        varargs_fn.contains("bbs.split"),
        "变参函数应被切分:\n{varargs_fn}"
    );
    assert!(
        varargs_fn.contains("va_arg"),
        "va_arg 应保留:\n{varargs_fn}"
    );

    let musttail_fn = func_region(&ir, "musttail_fn");
    assert!(
        !musttail_fn.contains("bbs.split"),
        "含 musttail 调用的块不应被切分:\n{musttail_fn}"
    );
    assert!(
        musttail_fn.contains("musttail call"),
        "musttail 调用应保留:\n{musttail_fn}"
    );

    let comdat_fn = func_region(&ir, "comdat_fn");
    assert!(
        comdat_fn.contains("bbs.split"),
        "comdat 函数应被切分:\n{comdat_fn}"
    );
    assert!(
        comdat_fn.contains("comdat"),
        "comdat 组归属应保留:\n{comdat_fn}"
    );

    let empty_fn = func_region(&ir, "empty_fn");
    assert!(
        !empty_fn.contains("bbs.split"),
        "仅终结符的空函数不应被切分:\n{empty_fn}"
    );
}
