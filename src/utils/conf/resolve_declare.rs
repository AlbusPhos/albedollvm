// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// src/utils/conf/resolve_declare.rs

//! `[resolve_declare]` 动态导入解析 Pass 的专属配置。
//!
//! 符号的“是否命中 / 概率抽样 / 分级”统一复用
//! [`super::target_func::TargetFuncConfig`]；本模块只负责该 Pass 的默认等级、
//! 默认抽样概率、内置运行时符号保留表以及额外的保留名单，避免维护第二套
//! 符号匹配引擎。

use serde::Deserialize;

use super::TAG;
use crate::pwarn;

const MIN_OBF_LEVEL: u8 = 0;
const MAX_OBF_LEVEL: u8 = 3;

const fn default_enabled() -> bool {
    true
}
const fn default_level() -> u8 {
    0
}
const fn default_other_pct() -> u8 {
    100
}
const fn default_resolve_functions() -> bool {
    true
}
const fn default_resolve_data() -> bool {
    true
}
const fn default_try_abi_candidates() -> bool {
    true
}
const fn default_resolve_plain_c() -> bool {
    true
}
const fn default_resolve_mangled_imports() -> bool {
    false
}

/// 必须保留为静态链接引用的编译器 / 运行时 / 链接器符号。
///
/// 这些符号一旦被改成运行时解析，可能破坏异常展开、栈探测、TLS、CFG/GS
/// 或解析桩自身的运行（例如桩内部编译出的 `memcpy` 调用），因此默认强制保留。
const BUILTIN_KEEP_EXACT: &[&str] = &[
    // Rust / C++ / SEH 异常与展开
    "rust_eh_personality",
    "__gxx_personality_v0",
    "__gxx_personality_seh0",
    "__gxx_personality_sj0",
    "__gcc_personality_v0",
    "__C_specific_handler",
    "__CxxFrameHandler",
    "__CxxFrameHandler2",
    "__CxxFrameHandler3",
    "__CxxFrameHandler4",
    "__rust_try",
    // 栈探测 / 安全 cookie / GS / CFG
    "__chkstk",
    "___chkstk_ms",
    "___chkstk",
    "__stack_chk_fail",
    "__stack_chk_fail_local",
    "__stack_chk_guard",
    "__security_cookie",
    "__security_check_cookie",
    "__GSHandlerCheck",
    "__GSHandlerCheck_EH",
    "__GSHandlerCheckCommon",
    "__guard_check_icall_fptr",
    "__guard_dispatch_icall_fptr",
    "_guard_check_icall",
    "_guard_dispatch_icall",
    "__report_gsfailure",
    "__report_rangecheckfailure",
    "__fastfail",
    "_fltused",
    // TLS
    "__tls_get_addr",
    "__tlsdesc_resolver",
    "_tls_index",
    "_tls_array",
    // 链接器 / CRT / 镜像标记
    "__dso_handle",
    "__TMC_END__",
    "_GLOBAL_OFFSET_TABLE_",
    "__data_start",
    "__bss_start",
    "_edata",
    "_end",
    "_init",
    "_fini",
    "_start",
    "__libc_start_main",
    "__libc_csu_init",
    "__libc_csu_fini",
    "__mh_execute_header",
    "_mh_execute_header",
    "__image_base__",
    "__ImageBase",
    "$a",
    "$t",
    "$d",
    "$x",
    "$c",
    "$f",
    // 延迟加载 / 链接器包装
    "__delayLoadHelper",
    "__delayLoadHelper2",
    "__real_",
    "__wrap_",
    // 解析桩自身可能使用的编译器内建 libcall（防止二次解析造成递归）
    "memcpy",
    "memmove",
    "memset",
    "memcmp",
    "bcmp",
    // 底层动态加载器符号：解析桩（lib-unknown）虽然走 PEB / auxv 零导入路径，
    // 但管线重复调度 ResolveDeclarePass 时必须避免把这些符号再次动态化。
    "dlopen",
    "dlclose",
    "dlsym",
    "dlerror",
    "dladdr",
    "GetProcAddress",
    "LoadLibraryA",
    "LoadLibraryW",
    "LoadLibraryExA",
    "LoadLibraryExW",
    "GetModuleHandleA",
    "GetModuleHandleW",
    "GetModuleHandleExA",
    "GetModuleHandleExW",
    "FreeLibrary",
    "LdrLoadDll",
    "LdrGetProcedureAddress",
    "LdrGetDllHandle",
    // 覆盖率 / 性能分析运行时
    "__llvm_profile_runtime",
    "__llvm_profile_write_file",
    "__gcov_init",
    "__gcov_exit",
    "__gcov_flush",
    "__cyg_profile_func_enter",
    "__cyg_profile_func_exit",
    "__mcount",
    "_mcount",
    "__gmon_start__",
];

const BUILTIN_KEEP_PREFIXES: &[&str] = &[
    // LLVM 内建与插件生成符号
    "llvm.",
    "_llvm_",
    "__llvm_",
    // 异常展开 / C++ ABI
    "_Unwind_",
    "__unw_",
    "__cxa_",
    "__gxx_personality",
    "__gcc_personality",
    // Rust 运行时与分配器 shim
    "__rust_",
    "__rustc_",
    // 栈 / GS / CFG / 安全
    "__chkstk",
    "___chkstk",
    "__stack_chk",
    "__security_",
    "__guard_",
    "_guard_",
    "__GSHandler",
    "__report_",
    // Sanitizer / 覆盖率 / 性能分析
    "__asan_",
    "__hwasan_",
    "__lsan_",
    "__msan_",
    "__tsan_",
    "__ubsan_",
    "__sanitizer_",
    "__profiling_",
    "__gcov",
    "__cyg_profile",
    "__llvm_profile",
    // 延迟加载 / 链接器包装
    "__delayLoadHelper",
    "__real_",
    "__wrap_",
    // TLS / 平台运行时
    "__tls_",
    "_tls_",
    // 链接器生成的段边界
    "__start_",
    "__stop_",
    "__init_array",
    "__fini_array",
    "__preinit_array",
    // Mach-O / PE 镜像标记
    "__mh_",
    "_mh_",
    "__image_base",
    "__ImageBase",
];

/// `[resolve_declare]` 顶层配置
///
/// 示例：
/// ```toml
/// [resolve_declare]
/// enabled = true
/// level = 1
/// other_pct = 100
///
/// # 符号选择 / 排除复用 target_func；未命中规则时由本段 other_pct / level 决定
/// [[target_func.rules]]
/// func = "VirtualProtect"
/// pass = ["resolve_declare"]
/// scope = "import"
/// level = 3
///
/// [[target_func.rules]]
/// func = "malloc"
/// pass = ["resolve_declare"]
/// scope = "import"
/// exclude = true
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ResolveDeclareConfig {
    /// 是否启用 ResolveDeclare Pass（默认 true）
    pub enabled: bool,
    /// 默认混淆等级：`0` 为传统 `obfstr`，`1..=3` 为 `obfstr2`（默认 1）
    pub level: u8,
    /// 未命中任何 target_func 规则时，按该百分比概率 (0..=100) 启用动态解析（默认 100）
    pub other_pct: u8,
    /// 是否启用内置运行时符号保留表（默认 true）
    pub enable_builtins: bool,
    /// 是否解析外部函数声明（默认 true）
    pub resolve_functions: bool,
    /// 是否解析外部全局数据声明（默认 true）
    pub resolve_data: bool,
    /// 是否解析 `__imp_load_*` 延迟加载槽（默认 false；延迟加载 DLL 可能尚未载入）
    pub resolve_delay_load: bool,
    /// 是否为每个符号同时尝试“平台归一化名 + ABI 修饰原名”两个候选（默认 true）
    pub try_abi_candidates: bool,
    /// 是否解析普通 C ABI 外部声明（默认 true；覆盖 libc / Win32 / C 共享库）
    pub resolve_plain_c: bool,
    /// 是否解析 Mangled（Rust / C++ / Swift）外部声明（默认 false）
    ///
    /// 编译期每个 CGU 都会出现指向同链接单元其他对象的 Mangled 声明；直接动态解析
    /// 会破坏静态链接。建议只在最终链接 / LTO 后阶段开启，或使用显式 target_func 规则。
    pub resolve_mangled_imports: bool,
    /// 是否解析带 `dso_local` 标记的声明（默认 false；这些声明通常由同一链接单元负责解析）
    pub resolve_dso_local: bool,
    /// 是否解析 `hidden` / `protected` 可见性的外部声明（默认 false；通常不是动态导出符号）
    pub resolve_hidden_visibility: bool,
}

impl Default for ResolveDeclareConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            level: default_level(),
            other_pct: default_other_pct(),
            enable_builtins: true,
            resolve_functions: default_resolve_functions(),
            resolve_data: default_resolve_data(),
            resolve_delay_load: false,
            try_abi_candidates: default_try_abi_candidates(),
            resolve_plain_c: default_resolve_plain_c(),
            resolve_mangled_imports: default_resolve_mangled_imports(),
            resolve_dso_local: false,
            resolve_hidden_visibility: false,
        }
    }
}

impl ResolveDeclareConfig {
    pub(super) fn finalize(&mut self) {
        if !self.enabled {
            return;
        }

        self.level = clamp_level("[resolve_declare] level", self.level);
        if self.other_pct > 100 {
            pwarn!(
                TAG,
                "[resolve_declare] other_pct = {} 超出 0..=100 范围，已截断为 100。",
                self.other_pct
            );
            self.other_pct = 100;
        }
    }

    /// 命中规则后的最终等级：优先使用规则等级，否则回退到本 Pass 默认等级。
    #[inline]
    #[must_use]
    pub fn effective_level(&self, rule_level: Option<u8>) -> u8 {
        clamp_level(
            "[resolve_declare] rule level",
            rule_level.unwrap_or(self.level),
        )
    }

    /// 判断符号是否必须保留为静态引用。
    ///
    /// - `lookup_name`：平台归一化后的动态查询名
    /// - `raw_name`：LLVM 原始声明名（含 `\x01` / `__imp_` 等）
    #[must_use]
    pub fn should_keep_symbol(&self, lookup_name: &str, raw_name: &str) -> bool {
        if !self.enabled {
            return true;
        }

        if self.enable_builtins
            && (Self::is_builtin_keep(lookup_name) || Self::is_builtin_keep(raw_name))
        {
            return true;
        }

        false
    }

    /// 内置保留表匹配（精确名 + 前缀）
    #[inline]
    #[must_use]
    pub fn is_builtin_keep(name: &str) -> bool {
        BUILTIN_KEEP_EXACT.contains(&name)
            || BUILTIN_KEEP_PREFIXES
                .iter()
                .any(|prefix| name.starts_with(prefix))
    }
}

#[inline]
fn clamp_level(context: &str, level: u8) -> u8 {
    if !(MIN_OBF_LEVEL..=MAX_OBF_LEVEL).contains(&level) {
        let clamped = level.clamp(MIN_OBF_LEVEL, MAX_OBF_LEVEL);
        pwarn!(
            TAG,
            "{} = {} 超出 {}..={} 范围，已调整为 {}。",
            context,
            level,
            MIN_OBF_LEVEL,
            MAX_OBF_LEVEL,
            clamped
        );
        clamped
    } else {
        level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_finalize_and_builtin_keep() {
        let toml_str = r#"
            enabled = true
            level = 9
            other_pct = 200
        "#;
        let mut cfg: ResolveDeclareConfig = toml::from_str(toml_str).unwrap();
        cfg.finalize();

        assert_eq!(cfg.level, 3);
        assert_eq!(cfg.other_pct, 100);

        assert!(cfg.should_keep_symbol("rust_eh_personality", "rust_eh_personality"));
        assert!(cfg.should_keep_symbol("_Unwind_Resume", "_Unwind_Resume"));
        assert!(!cfg.should_keep_symbol("VirtualProtect", "VirtualProtect"));
        assert!(!cfg.should_keep_symbol("malloc", "malloc"));
    }

    #[test]
    fn test_builtin_keep_table() {
        assert!(ResolveDeclareConfig::is_builtin_keep("__chkstk"));
        assert!(ResolveDeclareConfig::is_builtin_keep("___chkstk_ms"));
        assert!(ResolveDeclareConfig::is_builtin_keep("_Unwind_Resume"));
        assert!(ResolveDeclareConfig::is_builtin_keep("__asan_report_load8"));
        assert!(ResolveDeclareConfig::is_builtin_keep(
            "llvm.memcpy.p0.p0.i64"
        ));
        // 解析桩递归保护
        assert!(ResolveDeclareConfig::is_builtin_keep("memcpy"));
        assert!(ResolveDeclareConfig::is_builtin_keep("dlsym"));
        assert!(ResolveDeclareConfig::is_builtin_keep("GetProcAddress"));
        assert!(ResolveDeclareConfig::is_builtin_keep("LoadLibraryW"));
        assert!(!ResolveDeclareConfig::is_builtin_keep("VirtualAlloc"));
        assert!(!ResolveDeclareConfig::is_builtin_keep("malloc"));
    }

    #[test]
    fn test_effective_level() {
        let cfg = ResolveDeclareConfig {
            level: 2,
            ..ResolveDeclareConfig::default()
        };
        assert_eq!(cfg.effective_level(None), 2);
        assert_eq!(cfg.effective_level(Some(0)), 0);
        assert_eq!(cfg.effective_level(Some(9)), 3);
    }
}
