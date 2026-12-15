// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/resolve_declare/support.rs

//
// `resolve_declare` 零导入场景共享的构建配置。

/// 零导入通用配置：
/// - `stub_mem_builtins = true`：转发工具链原生 `compiler_builtins::mem`；
/// - `resolve_math_intrinsics = true`：消除 `llvm.pow` → `pow`。
///
/// 解析桩默认启用 `lib-unknown-sys` 的 `sys-auto-open`，未命中已加载模块时会
/// 在系统库目录中按需加载未载入的 `libm`；普通启动流程不需要显式 `-lm`。
pub const ZERO_IMPORT_TOML: &str = r#"
    [rust_toolchain]
    toolchain = "__TEST_TOOLCHAIN__"
    allocator = "talc"

    [resolve_declare]
    enabled = true
    level = 0
    other_pct = 100
    enable_builtins = false
    stub_mem_builtins = true
    resolve_math_intrinsics = true
"#;
