// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf/target_func.rs

//! `target_func` 规则引擎：函数名匹配与 Pass 目标选择决策；规则键为 snake_case
//! Pass 名，`[[target_func.rules]]` 支持 `func` / `path` / `passes` / `exclude` /
//! `scope`，未命中规则返回 `Abstain`，由各 Pass 自身概率参数决定。
//! 配置说明见 `docs/configuration.md`，匹配细节见 `src/utils/conf/target_func.rs`。

use std::cell::OnceCell;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, LazyLock, Mutex};

use dashmap::DashMap;
use memchr::{memchr, memchr2, memmem, memrchr};
use rustc_hash::FxBuildHasher;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use symbolic_demangle::Demangle;

use super::TAG;
use super::affine_encoding::AffineEncodingRuleConfig;
use super::anti_disassembly::AntiDisassemblyRuleConfig;
use super::basic_block_split::{BasicBlockSplitConfig, BasicBlockSplitRuleConfig};
use super::control_flow_entanglement::{
    ControlFlowEntanglementConfig, ControlFlowEntanglementRuleConfig,
};
use super::control_flow_flattening::{
    ControlFlowFlatteningConfig, ControlFlowFlatteningRuleConfig,
};
use super::mixed_boolean_arithmetic::MixedBooleanArithmeticRuleConfig;
use super::resolve_declare::ResolveDeclareRuleConfig;
use super::rust_remove_panic::RustRemovePanicRuleConfig;
use crate::{pdebug, pwarn};

const SUPPORTED_PASS_NAMES: &[&str] = &[
    "resolve_declare",
    "basic_block_split",
    "control_flow_entanglement",
    "control_flow_flattening",
    "anti_disassembly",
    "mixed_boolean_arithmetic",
    "affine_encoding",
    "rust_remove_panic",
];

/// Pass 名（snake_case）到日志展示名（PascalCase）的映射，覆盖全部 Pass 展示名
/// （含当前未接入 `target_func` 规则表的 `remove_leak` / `slice_obfuscation`）。
#[inline]
fn pass_display_name(pass_name: &str) -> &str {
    match pass_name {
        "remove_leak" => "RemoveLeak",
        "rust_remove_panic" => "RustRemovePanic",
        "slice_obfuscation" => "SliceObfuscation",
        "resolve_declare" => "ResolveDeclare",
        "basic_block_split" => "BasicBlockSplit",
        "control_flow_entanglement" => "ControlFlowEntanglement",
        "control_flow_flattening" => "ControlFlowFlattening",
        "anti_disassembly" => "AntiDisassembly",
        "mixed_boolean_arithmetic" => "MixedBooleanArithmetic",
        "affine_encoding" => "AffineEncoding",
        other => other,
    }
}

/// 全局符号 Demangle 与路径切分缓存的最大条目数。
const SYM_CACHE_MAX_ENTRIES: usize = 65_536;

/// 全局符号 Demangle 与路径切分缓存。
static SYM_CACHE: LazyLock<DashMap<Box<str>, Arc<ParsedSym>, FxBuildHasher>> =
    LazyLock::new(|| DashMap::with_capacity_and_hasher(256, FxBuildHasher));

/// 串行化缓存插入路径，保证容量上限严格成立（仅冷路径获取）。
static SYM_CACHE_INSERT_LOCK: Mutex<()> = Mutex::new(());

/// 支持在 TOML 中既可以写数组 `["a", "b"]` 也可以写单个字符串 `"a"`
fn deserialize_string_or_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrVec {
        Vec(Vec<String>),
        Single(String),
    }

    match StringOrVec::deserialize(deserializer)? {
        StringOrVec::Vec(v) => Ok(v),
        StringOrVec::Single(s) => Ok(vec![s]),
    }
}

/// 符号编码体系分类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SymAbi {
    Msvc,
    Itanium,
    Swift,
    Other,
}

impl SymAbi {
    #[inline]
    fn detect(raw_name: &str) -> Self {
        let bytes = raw_name.as_bytes();
        if bytes.starts_with(b"?") {
            Self::Msvc
        } else if bytes.starts_with(b"_R") || bytes.starts_with(b"__R") {
            Self::Other
        } else if bytes.starts_with(b"_$s") || bytes.starts_with(b"$s") {
            Self::Swift
        } else if bytes.starts_with(b"_Z")
            || bytes.starts_with(b"__Z")
            || memmem::find(bytes, b"_Z").is_some()
        {
            Self::Itanium
        } else {
            Self::Other
        }
    }
}

/// 目标平台符号格式；动态解析前需归一化为 `dlsym` / `GetProcAddress` 名称。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SymbolTarget {
    #[default]
    Unknown,
    Elf,
    MachO,
    /// 32 位 COFF（存在 `_foo` / `_foo@12` 修饰）。
    CoffX86,
    Coff,
    Wasm,
}

impl SymbolTarget {
    /// 从 LLVM 模块三元组推断目标格式。
    ///
    /// UEFI 与 Cygwin 都使用 PE/COFF 目标文件格式（UEFI 为 PE32+，Cygwin 为 PE），
    /// 因此与 Windows / MinGW 一同归入 COFF 分支。
    #[must_use]
    pub fn from_triple(triple: &str) -> Self {
        let lower = triple.to_ascii_lowercase();
        if lower.is_empty() {
            return Self::Unknown;
        }
        if lower.contains("windows")
            || lower.contains("msvc")
            || lower.contains("mingw")
            || lower.contains("cygwin")
            || lower.contains("uefi")
        {
            if lower.starts_with("i686")
                || lower.starts_with("i386")
                || lower.starts_with("i586")
                || lower.starts_with("i486")
                || lower.starts_with("x86-")
            {
                Self::CoffX86
            } else {
                Self::Coff
            }
        } else if lower.contains("apple")
            || lower.contains("darwin")
            || lower.contains("macos")
            || lower.contains("ios")
            || lower.contains("macho")
        {
            Self::MachO
        } else if lower.contains("wasm") {
            Self::Wasm
        } else {
            Self::Elf
        }
    }
}

/// 外部符号的表现形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportForm {
    #[default]
    Plain,
    /// DLL 导入指针槽：`__imp_foo` / `_imp_foo`。
    ImportPointer,
    /// 延迟加载槽：`__imp_load_foo` / `_imp_load_foo`。
    DelayLoad,
}

/// 外部声明的语义分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeclKind {
    #[default]
    Unspecified,
    Definition,
    Import,
    ImportSlot,
    DelayImport,
}

/// 规则作用域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeclScope {
    #[default]
    Any,
    #[serde(alias = "imports", alias = "external")]
    Import,
    #[serde(alias = "declaration", alias = "def", alias = "defined")]
    Definition,
    /// 仅匹配无导入 / 定义上下文的普通符号（`should_run` / `decide` 入口）。
    #[serde(alias = "unknown", alias = "plain")]
    Unspecified,
}

impl DeclScope {
    #[inline]
    #[must_use]
    pub const fn accepts(self, kind: DeclKind) -> bool {
        let is_import = matches!(
            kind,
            DeclKind::Import | DeclKind::ImportSlot | DeclKind::DelayImport
        );
        match self {
            Self::Any => true,
            Self::Import => is_import,
            // `FuncSymbol::new` 产生的 `Unspecified` 在 `scope` 匹配中按定义侧处理（`!is_import`）。
            Self::Definition => !is_import,
            Self::Unspecified => matches!(kind, DeclKind::Unspecified),
        }
    }
}

/// 从 LLVM 原始符号名剥离出的前后缀信息。
#[derive(Debug, Clone, Copy)]
struct AffixInfo<'a> {
    /// 剥离版本尾缀与优化后缀后的名称。
    base: &'a str,
    /// 仅剥离导入前后缀、保留 ABI 修饰的名称。
    imp_stripped: &'a str,
    form: ImportForm,
}

/// 外部导入符号的平台归一化结果。
#[derive(Debug, Clone, Copy)]
pub struct ImportSymbol<'a> {
    raw: &'a str,
    base: &'a str,
    lookup: &'a str,
    alt: &'a str,
    form: ImportForm,
    target: SymbolTarget,
}

impl<'a> ImportSymbol<'a> {
    #[must_use]
    pub fn new(raw_name: &'a str, target: SymbolTarget) -> Self {
        let strip_import_prefix = matches!(target, SymbolTarget::Coff | SymbolTarget::CoffX86);
        let info = Self::parse_affixes(raw_name, target, strip_import_prefix);
        let lookup = Self::platform_lookup(info.base, target);
        Self {
            raw: raw_name,
            base: info.base,
            lookup,
            alt: info.imp_stripped,
            form: info.form,
            target,
        }
    }

    /// 无平台上下文的函数名匹配入口：剥离导入前缀与 `@` 修饰。
    fn new_for_matching(raw_name: &'a str) -> Self {
        let target = SymbolTarget::Unknown;
        let info = Self::parse_affixes(raw_name, target, true);
        let lookup = Self::platform_lookup(info.base, target);
        Self {
            raw: raw_name,
            base: info.base,
            lookup,
            alt: info.imp_stripped,
            form: info.form,
            target,
        }
    }

    #[inline]
    #[must_use]
    pub const fn raw_name(&self) -> &'a str {
        self.raw
    }

    /// 目标平台动态查询名。
    #[inline]
    #[must_use]
    pub const fn lookup_name(&self) -> &'a str {
        self.lookup
    }

    /// 保留 ABI 修饰的备选查询名；与 `lookup_name` 相同则返回 `None`。
    #[inline]
    #[must_use]
    pub fn alt_name(&self) -> Option<&'a str> {
        (!self.alt.is_empty() && self.alt != self.lookup).then_some(self.alt)
    }

    #[inline]
    #[must_use]
    pub const fn form(&self) -> ImportForm {
        self.form
    }

    #[inline]
    #[must_use]
    pub const fn target(&self) -> SymbolTarget {
        self.target
    }

    #[inline]
    #[must_use]
    pub const fn is_import_slot(&self) -> bool {
        matches!(self.form, ImportForm::ImportPointer)
    }

    #[inline]
    #[must_use]
    pub const fn is_delay_load(&self) -> bool {
        matches!(self.form, ImportForm::DelayLoad)
    }

    #[inline]
    #[must_use]
    pub fn is_mangled(&self) -> bool {
        let name = self.lookup;
        name.starts_with("_R")
            || name.starts_with("__R")
            || name.starts_with("_Z")
            || name.starts_with("__Z")
            || name.starts_with("_$s")
            || name.starts_with("$s")
            || name.starts_with('?')
    }

    /// 动态解析候选名；仅 32 位 COFF 保留 ABI 修饰回退名。
    pub fn candidates(&self) -> impl Iterator<Item = &'a str> {
        let alt = if self.target == SymbolTarget::CoffX86 {
            self.alt_name()
        } else {
            None
        };
        [Some(self.lookup).filter(|name| !name.is_empty()), alt]
            .into_iter()
            .flatten()
    }

    /// 目标平台名称归一化。
    fn platform_lookup(base: &'a str, target: SymbolTarget) -> &'a str {
        if base.is_empty() {
            return base;
        }
        if target == SymbolTarget::CoffX86 && !base.as_bytes().starts_with(b"?") {
            // 32 位 COFF 的 cdecl / stdcall 会在对象符号前加 `_`；MSVC C++ `?` 修饰名保持原样。
            base.strip_prefix('_')
                .filter(|rest| !rest.is_empty())
                .unwrap_or(base)
        } else {
            // Mach-O 的 IR 符号名即 dlsym 逻辑名，`_exit` / `__cxa_atexit`
            // 不能剥离前导 `_`，否则会错解析成 `exit` / `_cxa_atexit`。
            base
        }
    }

    /// 剥离 `\x01`、导入前缀、版本尾缀与 LLVM 优化后缀。
    fn parse_affixes(raw: &str, target: SymbolTarget, strip_import_prefix: bool) -> AffixInfo<'_> {
        let mut s = raw.strip_prefix('\x01').unwrap_or(raw);
        let mut form = ImportForm::Plain;

        // `_imp_` / `__imp_` 前缀来自 COFF（DLL 导入槽），仅在调用方启用
        // `strip_import_prefix` 的匹配/清洗路径处理；延迟加载槽必须先于普通
        // `__imp_` 判断，避免把 `__imp_load_foo` 误剥成 `load_foo`。
        if strip_import_prefix {
            if let Some(rest) = s
                .strip_prefix("__imp_load_")
                .or_else(|| s.strip_prefix("_imp_load_"))
            {
                form = ImportForm::DelayLoad;
                s = rest;
            } else if let Some(rest) = s.strip_prefix("__imp_").or_else(|| s.strip_prefix("_imp_"))
            {
                form = ImportForm::ImportPointer;
                s = rest;
            }
        }
        if let Some(rest) = s.strip_prefix("switch.table.") {
            s = rest;
        }

        let imp_stripped = s;

        if !s.as_bytes().starts_with(b"?") {
            // Windows x86 fastcall 前导 `@`，以及 ELF 版本尾缀 / stdcall `@12` 尾缀。
            s = s.strip_prefix('@').unwrap_or(s);
            if let Some(at_idx) = memchr(b'@', s.as_bytes()) {
                let strip_at = if target == SymbolTarget::Elf {
                    // ELF 仅默认版本（`foo@@VER`）可截断为 `foo`；非默认版本
                    // `foo@VER` 保留原名，交由白名单校验拦截而非盲目解析。
                    s.as_bytes().get(at_idx + 1) == Some(&b'@')
                } else {
                    true
                };
                if strip_at {
                    s = &s[..at_idx];
                }
            }
        }

        // 剥离 `.llvm.*` / `.cold` / `.part.*` 等优化后缀；Mangled 名保留 `$` 后的合法片段。
        let bytes = s.as_bytes();
        let Some(first_dot) = memchr(b'.', bytes) else {
            return AffixInfo {
                base: s,
                imp_stripped,
                form,
            };
        };

        if bytes.starts_with(b"_Z")
            || bytes.starts_with(b"__Z")
            || bytes.starts_with(b"_R")
            || bytes.starts_with(b"__R")
            || bytes.starts_with(b"_$s")
            || bytes.starts_with(b"$s")
        {
            let search_start = memrchr(b'$', &bytes[first_dot..])
                .map_or(first_dot, |rel_dollar| first_dot + rel_dollar + 1);
            let mut i = search_start;
            while i < bytes.len() {
                if let Some(rel) = memchr(b'.', &bytes[i..]) {
                    let dot = i + rel;
                    if (dot == 0 || bytes[dot - 1] != b'.')
                        && (dot + 1 == bytes.len() || bytes[dot + 1] != b'.')
                    {
                        s = &s[..dot];
                        break;
                    }
                    i = dot + 2;
                } else {
                    break;
                }
            }
            return AffixInfo {
                base: s,
                imp_stripped,
                form,
            };
        }

        let tail = &bytes[first_dot..];
        let mut cut = tail.len();
        for suffix in [
            b".llvm.".as_slice(),
            b".cold".as_slice(),
            b".part.".as_slice(),
            b".constprop.".as_slice(),
            b".isra.".as_slice(),
            b".lto_priv.".as_slice(),
            b".localalias".as_slice(),
        ] {
            if let Some(idx) = memmem::find(&tail[..cut], suffix) {
                cut = idx;
            }
        }

        AffixInfo {
            base: &s[..first_dot + cut],
            imp_stripped,
            form,
        }
    }
}

/// `[target_func]` 顶层配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TargetFuncConfig {
    #[serde(default)]
    #[serde(alias = "rule")]
    pub rules: Vec<TargetFuncRule>,
}

// 项目配置规范要求显式写出 Default，避免 derive 隐式变化。
#[allow(clippy::derivable_impls)]
impl Default for TargetFuncConfig {
    fn default() -> Self {
        Self { rules: Vec::new() }
    }
}

/// `target_func` 规则中的 Pass 专有配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PassRule {
    ResolveDeclare(ResolveDeclareRuleConfig),
    BasicBlockSplit(BasicBlockSplitRuleConfig),
    ControlFlowEntanglement(ControlFlowEntanglementRuleConfig),
    ControlFlowFlattening(ControlFlowFlatteningRuleConfig),
    AntiDisassembly(AntiDisassemblyRuleConfig),
    MixedBooleanArithmetic(MixedBooleanArithmeticRuleConfig),
    AffineEncoding(AffineEncodingRuleConfig),
    RustRemovePanic(RustRemovePanicRuleConfig),
}

impl PassRule {
    #[inline]
    pub fn pass_name(&self) -> &'static str {
        match self {
            Self::ResolveDeclare(_) => "resolve_declare",
            Self::BasicBlockSplit(_) => "basic_block_split",
            Self::ControlFlowEntanglement(_) => "control_flow_entanglement",
            Self::ControlFlowFlattening(_) => "control_flow_flattening",
            Self::AntiDisassembly(_) => "anti_disassembly",
            Self::MixedBooleanArithmetic(_) => "mixed_boolean_arithmetic",
            Self::AffineEncoding(_) => "affine_encoding",
            Self::RustRemovePanic(_) => "rust_remove_panic",
        }
    }

    #[inline]
    pub fn as_resolve_declare(&self) -> Option<&ResolveDeclareRuleConfig> {
        match self {
            Self::ResolveDeclare(cfg) => Some(cfg),
            Self::BasicBlockSplit(_)
            | Self::ControlFlowEntanglement(_)
            | Self::ControlFlowFlattening(_)
            | Self::AntiDisassembly(_)
            | Self::MixedBooleanArithmetic(_)
            | Self::AffineEncoding(_)
            | Self::RustRemovePanic(_) => None,
        }
    }

    #[inline]
    pub fn as_basic_block_split(&self) -> Option<&BasicBlockSplitRuleConfig> {
        match self {
            Self::BasicBlockSplit(cfg) => Some(cfg),
            Self::ResolveDeclare(_)
            | Self::ControlFlowEntanglement(_)
            | Self::ControlFlowFlattening(_)
            | Self::AntiDisassembly(_)
            | Self::MixedBooleanArithmetic(_)
            | Self::AffineEncoding(_)
            | Self::RustRemovePanic(_) => None,
        }
    }

    #[inline]
    pub fn as_control_flow_entanglement(&self) -> Option<&ControlFlowEntanglementRuleConfig> {
        match self {
            Self::ControlFlowEntanglement(cfg) => Some(cfg),
            Self::ResolveDeclare(_)
            | Self::BasicBlockSplit(_)
            | Self::ControlFlowFlattening(_)
            | Self::AntiDisassembly(_)
            | Self::MixedBooleanArithmetic(_)
            | Self::AffineEncoding(_)
            | Self::RustRemovePanic(_) => None,
        }
    }

    #[inline]
    pub fn as_control_flow_flattening(&self) -> Option<&ControlFlowFlatteningRuleConfig> {
        match self {
            Self::ControlFlowFlattening(cfg) => Some(cfg),
            Self::ResolveDeclare(_)
            | Self::BasicBlockSplit(_)
            | Self::ControlFlowEntanglement(_)
            | Self::AntiDisassembly(_)
            | Self::MixedBooleanArithmetic(_)
            | Self::AffineEncoding(_)
            | Self::RustRemovePanic(_) => None,
        }
    }

    #[inline]
    pub fn as_anti_disassembly(&self) -> Option<&AntiDisassemblyRuleConfig> {
        match self {
            Self::AntiDisassembly(cfg) => Some(cfg),
            Self::ResolveDeclare(_)
            | Self::BasicBlockSplit(_)
            | Self::ControlFlowEntanglement(_)
            | Self::ControlFlowFlattening(_)
            | Self::MixedBooleanArithmetic(_)
            | Self::AffineEncoding(_)
            | Self::RustRemovePanic(_) => None,
        }
    }

    #[inline]
    pub fn as_mixed_boolean_arithmetic(&self) -> Option<&MixedBooleanArithmeticRuleConfig> {
        match self {
            Self::MixedBooleanArithmetic(cfg) => Some(cfg),
            Self::ResolveDeclare(_)
            | Self::BasicBlockSplit(_)
            | Self::ControlFlowEntanglement(_)
            | Self::ControlFlowFlattening(_)
            | Self::AntiDisassembly(_)
            | Self::AffineEncoding(_)
            | Self::RustRemovePanic(_) => None,
        }
    }

    #[inline]
    pub fn as_affine_encoding(&self) -> Option<&AffineEncodingRuleConfig> {
        match self {
            Self::AffineEncoding(cfg) => Some(cfg),
            Self::ResolveDeclare(_)
            | Self::BasicBlockSplit(_)
            | Self::ControlFlowEntanglement(_)
            | Self::ControlFlowFlattening(_)
            | Self::AntiDisassembly(_)
            | Self::MixedBooleanArithmetic(_)
            | Self::RustRemovePanic(_) => None,
        }
    }

    #[inline]
    pub fn as_rust_remove_panic(&self) -> Option<&RustRemovePanicRuleConfig> {
        match self {
            Self::RustRemovePanic(cfg) => Some(cfg),
            Self::ResolveDeclare(_)
            | Self::BasicBlockSplit(_)
            | Self::ControlFlowEntanglement(_)
            | Self::ControlFlowFlattening(_)
            | Self::AntiDisassembly(_)
            | Self::MixedBooleanArithmetic(_)
            | Self::AffineEncoding(_) => None,
        }
    }

    fn finalize(&mut self, rule_index: usize, cff_cfg: &ControlFlowFlatteningConfig) {
        match self {
            Self::ResolveDeclare(cfg) => cfg.finalize(rule_index),
            Self::BasicBlockSplit(cfg) => cfg.finalize(rule_index),
            Self::ControlFlowEntanglement(cfg) => cfg.finalize(rule_index),
            Self::ControlFlowFlattening(cfg) => cfg.finalize(rule_index),
            Self::AntiDisassembly(cfg) => cfg.finalize(rule_index),
            Self::MixedBooleanArithmetic(cfg) => cfg.finalize(rule_index),
            Self::AffineEncoding(cfg) => cfg.finalize(rule_index),
            Self::RustRemovePanic(cfg) => cfg.finalize(rule_index),
        }
    }
}

/// 将 `passes = { pass_name = { ... } }` 按键名分发到对应的 [`PassRule`] 变体。
fn deserialize_pass_rules<'de, D>(deserializer: D) -> Result<HashMap<String, PassRule>, D::Error>
where
    D: Deserializer<'de>,
{
    struct PassRulesVisitor;

    impl<'de> Visitor<'de> for PassRulesVisitor {
        type Value = HashMap<String, PassRule>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a map of pass names to pass rule configurations")
        }

        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: MapAccess<'de>,
        {
            let mut rules = HashMap::new();
            while let Some(key) = map.next_key::<String>()? {
                let rule = match key.as_str() {
                    "resolve_declare" => {
                        PassRule::ResolveDeclare(map.next_value::<ResolveDeclareRuleConfig>()?)
                    }
                    "basic_block_split" => {
                        PassRule::BasicBlockSplit(map.next_value::<BasicBlockSplitRuleConfig>()?)
                    }
                    "control_flow_entanglement" => PassRule::ControlFlowEntanglement(
                        map.next_value::<ControlFlowEntanglementRuleConfig>()?,
                    ),
                    "control_flow_flattening" => PassRule::ControlFlowFlattening(
                        map.next_value::<ControlFlowFlatteningRuleConfig>()?,
                    ),
                    "anti_disassembly" => {
                        PassRule::AntiDisassembly(map.next_value::<AntiDisassemblyRuleConfig>()?)
                    }
                    "mixed_boolean_arithmetic" => PassRule::MixedBooleanArithmetic(
                        map.next_value::<MixedBooleanArithmeticRuleConfig>()?,
                    ),
                    "affine_encoding" => {
                        PassRule::AffineEncoding(map.next_value::<AffineEncodingRuleConfig>()?)
                    }
                    "rust_remove_panic" => {
                        PassRule::RustRemovePanic(map.next_value::<RustRemovePanicRuleConfig>()?)
                    }
                    _ => {
                        return Err(de::Error::unknown_field(&key, SUPPORTED_PASS_NAMES));
                    }
                };
                rules.insert(key, rule);
            }
            Ok(rules)
        }
    }

    deserializer.deserialize_map(PassRulesVisitor)
}

/// 符号规则决策结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetDecision<'a> {
    Skip,
    /// 未命中规则，交由 Pass 专属配置抽样。
    Abstain,
    Explicit {
        /// 显式列出当前 Pass 的专有配置；通配规则命中时为 `None`。
        config: Option<&'a PassRule>,
    },
}

impl TargetFuncConfig {
    pub(super) fn finalize(&mut self, cff_cfg: &ControlFlowFlatteningConfig) {
        self.rules.retain_mut(|rule| {
            if let Some(func) = rule.func.take() {
                let trimmed = func.trim();
                if trimmed.is_empty() {
                    pwarn!(
                        TAG,
                        "[[target_func.rules]] 存在仅含空白的 func，已忽略该 func。"
                    );
                } else if trimmed.len() != func.len() {
                    rule.func = Some(trimmed.to_owned());
                } else {
                    rule.func = Some(func);
                }
            }

            if !rule.path.is_empty() {
                let mut normalized = Vec::with_capacity(rule.path.len());
                for segment in std::mem::take(&mut rule.path) {
                    let trimmed = segment.trim();
                    if trimmed.is_empty() {
                        pwarn!(
                            TAG,
                            "[[target_func.rules]] 存在仅含空白的 path 段，已忽略该段。"
                        );
                    } else if trimmed.len() != segment.len() {
                        normalized.push(trimmed.to_owned());
                    } else {
                        normalized.push(segment);
                    }
                }
                rule.path = normalized;
            }

            if rule.is_empty() {
                pwarn!(
                    TAG,
                    "[[target_func.rules]] 存在 func 与 path 均为空的无效规则，已忽略。"
                );
                return false;
            }
            true
        });

        for (rule_index, rule) in self.rules.iter_mut().enumerate() {
            let mut pass_names: Vec<String> = rule.passes.keys().cloned().collect();
            pass_names.sort();
            for pass_name in pass_names {
                let Some(pass_rule) = rule.passes.get_mut(&pass_name) else {
                    continue;
                };
                if pass_rule.pass_name() != pass_name {
                    pwarn!(
                        TAG,
                        "[[target_func.rules]] #{} passes.{} 与 PassRule {} 类型不一致，已跳过校验。",
                        rule_index,
                        pass_name,
                        pass_rule.pass_name()
                    );
                    continue;
                }
                pass_rule.finalize(rule_index, cff_cfg);
            }
        }
    }

    /// 判断指定函数 `raw_name` 是否应当运行 `pass_name`
    #[inline]
    pub fn should_run(&self, raw_name: &str, pass_name: &str) -> bool {
        if raw_name.is_empty() || pass_name.is_empty() {
            return false;
        }
        let sym = FuncSymbol::new(raw_name);
        self.should_run_symbol(&sym, pass_name)
    }

    /// 判断指定外部导入声明是否应当运行 `pass_name`
    #[inline]
    pub fn should_run_import(
        &self,
        raw_name: &str,
        target: SymbolTarget,
        decl: DeclKind,
        pass_name: &str,
    ) -> bool {
        matches!(
            self.decide_import(raw_name, target, decl, pass_name),
            TargetDecision::Explicit { .. }
        )
    }

    /// 未携带导入 / 定义上下文的普通符号决策入口；`Unspecified` 按定义侧处理。
    #[inline]
    pub fn decide<'a>(&'a self, raw_name: &str, pass_name: &str) -> TargetDecision<'a> {
        if raw_name.is_empty() || pass_name.is_empty() {
            return TargetDecision::Skip;
        }
        self.decide_symbol(&FuncSymbol::new(raw_name), pass_name)
    }

    /// 针对外部导入声明的决策入口
    #[inline]
    pub fn decide_import<'a>(
        &'a self,
        raw_name: &str,
        target: SymbolTarget,
        decl: DeclKind,
        pass_name: &str,
    ) -> TargetDecision<'a> {
        if raw_name.is_empty() || pass_name.is_empty() {
            return TargetDecision::Skip;
        }
        self.decide_symbol(&FuncSymbol::new_import(raw_name, target, decl), pass_name)
    }

    /// 核心决策入口
    #[inline]
    pub fn should_run_symbol(&self, sym: &FuncSymbol<'_>, pass_name: &str) -> bool {
        matches!(
            self.decide_symbol(sym, pass_name),
            TargetDecision::Explicit { .. }
        )
    }

    /// 是否存在显式列出 `pass_name` 的启用规则命中（空 `passes` 通配规则不算）。
    pub fn has_dedicated_include(&self, sym: &FuncSymbol<'_>, pass_name: &str) -> bool {
        self.rules.iter().any(|rule| {
            !rule.exclude && rule.passes.contains_key(pass_name) && rule.matches_symbol(sym)
        })
    }

    /// 排除规则优先，否则取首个命中的启用规则；命中仅指定给其他 Pass 的启用规则时
    /// 返回 [`TargetDecision::Skip`]，未命中任何规则返回 [`TargetDecision::Abstain`]。
    pub fn decide_symbol<'a>(
        &'a self,
        sym: &FuncSymbol<'_>,
        pass_name: &str,
    ) -> TargetDecision<'a> {
        let raw = sym.raw_name();
        if raw.is_empty() || pass_name.is_empty() {
            return TargetDecision::Skip;
        }

        let mut matched_include: Option<(usize, &TargetFuncRule)> = None;
        let mut assigned_other: Option<usize> = None;
        let display_name = pass_display_name(pass_name);

        for (idx, rule) in self.rules.iter().enumerate() {
            let applies = rule.applies_to_pass(pass_name);
            if rule.exclude {
                if applies && rule.matches_symbol(sym) {
                    pdebug!(
                        TAG,
                        "[{}] 函数 {} 命中排除规则 #{}，跳过。",
                        display_name,
                        raw,
                        idx
                    );
                    return TargetDecision::Skip;
                }
                continue;
            }

            if matched_include.is_none() {
                if applies {
                    if rule.matches_symbol(sym) {
                        matched_include = Some((idx, rule));
                    }
                } else if assigned_other.is_none() && rule.matches_symbol(sym) {
                    assigned_other = Some(idx);
                }
            }
        }

        if let Some((idx, rule)) = matched_include {
            // 首个命中的启用规则若是全 Pass 通配，其后的专用规则不会生效；显式告警避免
            // 用户以为 `passes = { <pass> = {...} }` 的覆盖已应用。
            if !rule.passes.contains_key(pass_name)
                && let Some((later_idx, _)) =
                    self.rules
                        .iter()
                        .enumerate()
                        .skip(idx + 1)
                        .find(|(_, later)| {
                            !later.exclude
                                && later.passes.contains_key(pass_name)
                                && later.matches_symbol(sym)
                        })
            {
                pwarn!(
                    TAG,
                    "[{}] 函数 {} 首个命中的启用规则 #{} 为全 Pass 通配，规则 #{} 的显式配置不会生效；请将专用规则前置或合并两条规则。",
                    display_name,
                    raw,
                    idx,
                    later_idx
                );
            }
            pdebug!(
                TAG,
                "[{}] 函数 {} 命中启用规则 #{}，执行。",
                display_name,
                raw,
                idx
            );
            return TargetDecision::Explicit {
                config: rule.passes.get(pass_name),
            };
        }

        if let Some(idx) = assigned_other {
            pdebug!(
                TAG,
                "[{}] 函数 {} 已被规则 #{} 指定给其他 Pass，跳过本 Pass。",
                display_name,
                raw,
                idx
            );
            return TargetDecision::Skip;
        }

        TargetDecision::Abstain
    }
}

/// 函数匹配规则：`[[target_func.rules]]`。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TargetFuncRule {
    /// 目标函数名；不填则匹配 `path` 下所有函数。
    pub func: Option<String>,
    /// 模块/命名空间/类型路径段列表。
    #[serde(default, deserialize_with = "deserialize_string_or_vec")]
    pub path: Vec<String>,
    /// 生效 Pass 及其专有配置；为空表示全部 Pass 通配。
    #[serde(default, alias = "pass", deserialize_with = "deserialize_pass_rules")]
    pub passes: HashMap<String, PassRule>,
    /// 是否作为排除规则（`true` 时优先于启用规则匹配）。
    pub exclude: bool,
    /// 规则匹配的符号上下文（`any` / `import` / `definition` / `unspecified`）。
    #[serde(default)]
    pub scope: DeclScope,
}

// 项目配置规范要求显式写出 Default，避免 derive 隐式变化。
#[allow(clippy::derivable_impls)]
impl Default for TargetFuncRule {
    fn default() -> Self {
        Self {
            func: None,
            path: Vec::new(),
            passes: HashMap::new(),
            exclude: false,
            scope: DeclScope::default(),
        }
    }
}

impl TargetFuncRule {
    #[inline]
    pub fn applies_to_pass(&self, pass_name: &str) -> bool {
        self.passes.is_empty() || self.passes.contains_key(pass_name)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.func.as_ref().is_none_or(|f| f.is_empty())
            && Self::path_segments(&self.path).next().is_none()
    }

    #[inline]
    fn path_segments(path: &[String]) -> impl DoubleEndedIterator<Item = &str> {
        path.iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty() && !ParsedSym::is_ignored_keyword(s))
    }

    #[inline]
    pub fn matches(&self, raw_name: &str) -> bool {
        if self.is_empty() || raw_name.is_empty() {
            return false;
        }
        let sym = FuncSymbol::new(raw_name);
        self.matches_symbol(&sym)
    }

    #[inline]
    pub fn matches_symbol(&self, sym: &FuncSymbol<'_>) -> bool {
        if self.is_empty()
            || !self.scope.accepts(sym.decl_kind())
            || !self.may_match_raw(sym.cleaned_raw, sym.abi)
        {
            return false;
        }
        self.matches_parsed(sym.parsed())
    }

    /// 命中 `rules` 中任意一条即返回 `true`。
    #[inline]
    pub fn matches_any(rules: &[Self], raw_name: &str) -> bool {
        if rules.is_empty() || raw_name.is_empty() {
            return false;
        }
        let sym = FuncSymbol::new(raw_name);
        rules.iter().any(|rule| rule.matches_symbol(&sym))
    }

    /// 未解修饰预筛：正向 ABI 按 `path -> func`，MSVC 逆向按 `func -> path.rev()` 推进游标。
    #[inline]
    fn may_match_raw(&self, raw_name: &str, abi: SymAbi) -> bool {
        if raw_name.is_empty() {
            return false;
        }
        let mut cursor = 0usize;
        let mut prev_token = "";

        if abi == SymAbi::Msvc {
            if let Some(func) = &self.func
                && !func.is_empty()
                && !Self::advance_raw_token(
                    raw_name,
                    &mut cursor,
                    &mut prev_token,
                    func,
                    SymAbi::Msvc,
                )
            {
                return false;
            }
            for seg in Self::path_segments(&self.path).rev() {
                if !Self::advance_raw_token(
                    raw_name,
                    &mut cursor,
                    &mut prev_token,
                    seg,
                    SymAbi::Msvc,
                ) {
                    return false;
                }
            }
        } else {
            for seg in Self::path_segments(&self.path) {
                if !Self::advance_raw_token(raw_name, &mut cursor, &mut prev_token, seg, abi) {
                    return false;
                }
            }
            if let Some(func) = &self.func
                && !func.is_empty()
                && !Self::advance_raw_token(raw_name, &mut cursor, &mut prev_token, func, abi)
            {
                return false;
            }
        }
        true
    }

    /// 按 ABI 做未解修饰名预筛：常规分支在 `raw_name[cursor..]` 匹配并推进游标；
    /// 闭包标记、Itanium 标准库替换名、Swift 名称与回溯兜底可只确认命中而不推进游标。
    #[inline]
    fn advance_raw_token<'a>(
        raw_name: &str,
        cursor: &mut usize,
        prev_token: &mut &'a str,
        token: &'a str,
        abi: SymAbi,
    ) -> bool {
        let clean_token = token.strip_prefix('~').unwrap_or(token);
        if clean_token.is_empty() {
            return true;
        }
        if clean_token == *prev_token {
            return true;
        }
        *prev_token = clean_token;

        if ParsedSym::is_closure_marker(clean_token) {
            let raw_bytes = raw_name.as_bytes();
            return memmem::find(raw_bytes, b"closure").is_some()
                || memmem::find(raw_bytes, b"NC").is_some();
        }
        if !clean_token.bytes().all(ParsedSym::is_ident_byte) {
            return true;
        }
        // Itanium 标准库替换名（`St`/`Ss` 等）不推进 cursor，避免误匹配函数参数。
        if abi == SymAbi::Itanium && Self::is_itanium_std_substitution(clean_token) {
            let raw_bytes = raw_name.as_bytes();
            return memchr(b'S', raw_bytes).is_some()
                || memmem::find(raw_bytes, clean_token.as_bytes()).is_some();
        }
        if abi == SymAbi::Swift && (clean_token == "Swift" || clean_token == "ObjectiveC") {
            return true;
        }

        if Self::find_token_from(raw_name, *cursor, clean_token, cursor) {
            return true;
        }

        // Swift 驼峰子词替换兜底。
        if abi == SymAbi::Swift
            && clean_token.bytes().skip(1).any(|b| b.is_ascii_uppercase())
            && raw_name[*cursor..].bytes().any(|b| b.is_ascii_uppercase())
        {
            return true;
        }

        // 回溯引用兜底（MSVC 索引替换 / Rust v0 / Itanium 压缩重复段）。
        let mut dummy = 0;
        *cursor > 0 && Self::find_token_from(&raw_name[..*cursor], 0, clean_token, &mut dummy)
    }

    #[inline]
    fn find_token_from(
        haystack: &str,
        mut search_from: usize,
        clean_token: &str,
        out_cursor: &mut usize,
    ) -> bool {
        let bytes = haystack.as_bytes();
        let needle = clean_token.as_bytes();
        while search_from + needle.len() <= bytes.len() {
            if let Some(rel_pos) = memmem::find(&bytes[search_from..], needle) {
                let abs_pos = search_from + rel_pos;
                // 左边界不变式：在任何 Mangled 规则中，独立段标识符的起点绝不可能紧跟在小写字母 `a..=z` 之后
                if abs_pos == 0 || !bytes[abs_pos - 1].is_ascii_lowercase() {
                    *out_cursor = abs_pos + needle.len();
                    return true;
                }
                search_from = abs_pos + 1;
            } else {
                break;
            }
        }
        false
    }

    /// C++ Itanium ABI 中会被压缩为 `St`/`Sa`/`Sb`/`Ss`/`Si`/`So`/`Sd` 的标准库标识符
    #[inline]
    fn is_itanium_std_substitution(token: &str) -> bool {
        matches!(
            token,
            "std"
                | "allocator"
                | "basic_string"
                | "string"
                | "char_traits"
                | "basic_istream"
                | "istream"
                | "basic_ostream"
                | "ostream"
                | "basic_iostream"
                | "iostream"
        )
    }

    /// Demangle 后按路径子序列精确验证。
    fn matches_parsed(&self, parsed: &ParsedSym) -> bool {
        let total = parsed.seg_count();
        if total == 0 {
            return false;
        }

        // 1. 若指定了目标函数名 `func`
        if let Some(target_func) = &self.func
            && !target_func.is_empty()
        {
            if ParsedSym::is_closure_marker(target_func) {
                return parsed.has_closure_suffix && self.match_path_subsequence(parsed, total - 1);
            }
            if parsed.has_closure_suffix || parsed.segment(total - 1) != target_func {
                return false;
            }
            return self.match_path_subsequence(parsed, total - 1);
        }

        // 2. 若未指定 `func`（匹配 `path` 下的所有函数或闭包）
        // 若末尾是闭包段，则允许 `path` 匹配包括外层函数名及闭包段在内的全部路径；否则排除最后一个函数名段
        let path_len = if parsed.has_closure_suffix {
            total
        } else {
            total.saturating_sub(1)
        };
        self.match_path_subsequence(parsed, path_len)
    }

    /// 要求 `path` 段按顺序命中 `parsed` 路径段（允许跳词）。
    #[inline]
    fn match_path_subsequence(&self, parsed: &ParsedSym, path_seg_len: usize) -> bool {
        let mut cursor = 0usize;
        for target_seg in Self::path_segments(&self.path) {
            if cursor >= path_seg_len {
                return false;
            }
            let is_target_closure = ParsedSym::is_closure_marker(target_seg);
            let mut found = false;
            while cursor < path_seg_len {
                let seg = parsed.segment(cursor);
                cursor += 1;
                if if is_target_closure {
                    ParsedSym::is_closure_marker(seg)
                } else {
                    seg == target_seg
                } {
                    found = true;
                    break;
                }
            }
            if !found {
                return false;
            }
        }
        true
    }
}

/// 函数的惰性解析上下文。
#[derive(Clone)]
pub struct FuncSymbol<'a> {
    original_raw: &'a str,
    cleaned_raw: &'a str,
    abi: SymAbi,
    decl: DeclKind,
    import: ImportSymbol<'a>,
    parsed: OnceCell<Arc<ParsedSym>>,
}

impl<'a> FuncSymbol<'a> {
    #[inline]
    pub fn new(raw_name: &'a str) -> Self {
        let import = ImportSymbol::new_for_matching(raw_name);
        let cleaned_raw = import.base;
        Self {
            original_raw: raw_name,
            cleaned_raw,
            abi: SymAbi::detect(cleaned_raw),
            decl: DeclKind::Unspecified,
            import,
            parsed: OnceCell::new(),
        }
    }

    /// 外部导入声明上下文，规则匹配使用平台归一化后的名称。
    #[inline]
    pub fn new_import(raw_name: &'a str, target: SymbolTarget, decl: DeclKind) -> Self {
        let import = ImportSymbol::new(raw_name, target);
        let cleaned_raw = import.lookup_name();
        Self {
            original_raw: raw_name,
            cleaned_raw,
            abi: SymAbi::detect(cleaned_raw),
            decl,
            import,
            parsed: OnceCell::new(),
        }
    }

    #[inline]
    pub const fn raw_name(&self) -> &'a str {
        self.cleaned_raw
    }

    #[inline]
    pub const fn original_raw_name(&self) -> &'a str {
        self.original_raw
    }

    #[inline]
    pub const fn decl_kind(&self) -> DeclKind {
        self.decl
    }

    #[inline]
    pub const fn import_symbol(&self) -> ImportSymbol<'a> {
        self.import
    }

    #[inline]
    fn parsed(&self) -> &ParsedSym {
        self.parsed
            .get_or_init(|| ParsedSym::parse_and_cache(self.cleaned_raw))
            .as_ref()
    }
}

/// 驻留于全局缓存中的路径段解析结果。
struct ParsedSym {
    demangled: Box<str>,
    segments: Box<[(u16, u16)]>,
    has_closure_suffix: bool,
}

impl ParsedSym {
    #[inline]
    const fn is_ident_byte(b: u8) -> bool {
        b.is_ascii_alphanumeric() || b == b'_'
    }

    #[inline]
    fn is_closure_marker(s: &str) -> bool {
        s == "closure" || s == "{{closure}}" || (s.starts_with("{closure") && s.ends_with('}'))
    }

    #[inline]
    fn is_ignored_keyword(s: &str) -> bool {
        matches!(s, "as" | "mut" | "const" | "dyn")
    }

    #[inline]
    fn seg_count(&self) -> usize {
        self.segments.len()
    }

    #[inline]
    fn segment(&self, idx: usize) -> &str {
        let (start, end) = self.segments[idx];
        &self.demangled[start as usize..end as usize]
    }

    #[cold]
    #[inline(never)]
    fn parse_and_cache(cleaned_raw: &str) -> Arc<Self> {
        if let Some(sym) = SYM_CACHE.get(cleaned_raw) {
            return Arc::clone(sym.value());
        }
        let parsed = Arc::new(Self::parse_owned(cleaned_raw));
        let _guard = SYM_CACHE_INSERT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(sym) = SYM_CACHE.get(cleaned_raw) {
            return Arc::clone(sym.value());
        }
        // 达到容量上限后不再插入新条目，调用方继续使用本次解析结果。
        if SYM_CACHE.len() >= SYM_CACHE_MAX_ENTRIES {
            return parsed;
        }
        let key: Box<str> = Box::from(cleaned_raw);
        SYM_CACHE.insert(key, Arc::clone(&parsed));
        parsed
    }

    fn parse_owned(cleaned_raw: &str) -> Self {
        let demangled: Box<str> = symbolic_common::Name::from(cleaned_raw)
            .demangle(symbolic_demangle::DemangleOptions::name_only())
            .map_or_else(|| Box::from(cleaned_raw), String::into_boxed_str);

        let mut segments = Vec::with_capacity(16);
        let has_closure_suffix = Self::tokenize(&demangled, &mut segments);

        Self {
            demangled,
            segments: segments.into_boxed_slice(),
            has_closure_suffix,
        }
    }

    pub(crate) fn strip_compiler_affixes(s: &str) -> &str {
        ImportSymbol::parse_affixes(s, SymbolTarget::Unknown, true).base
    }

    fn tokenize(full: &str, segments: &mut Vec<(u16, u16)>) -> bool {
        let bytes = full.as_bytes();
        let len = bytes.len();
        if len == 0 || len > u16::MAX as usize {
            return false;
        }

        let mut has_closure_suffix = false;
        let mut i = 0usize;

        while i < len {
            let b = bytes[i];

            if b == b'{' {
                let start = i;
                i = Self::skip_balanced(bytes, i, b'{', b'}');
                if bytes[start..].starts_with(b"{{closure}}")
                    || bytes[start..].starts_with(b"{closure")
                {
                    has_closure_suffix = true;
                    segments.push((start as u16, i as u16));
                }
                continue;
            }

            if b == b'(' && bytes[i..].starts_with(b"(anonymous namespace)") {
                i += "(anonymous namespace)".len();
                continue;
            }
            if b == b'<' && i > 0 && bytes[i - 1] == b':' {
                i = Self::skip_balanced(bytes, i, b'<', b'>');
                continue;
            }

            // 非标识符字符（C++ 析构 `~` 除外）作为分隔符跳过。
            if !Self::is_ident_byte(b)
                && !(b == b'~' && i + 1 < len && Self::is_ident_byte(bytes[i + 1]))
            {
                i += 1;
                continue;
            }

            let start = i;
            if bytes[i..].starts_with(b"operator")
                && (i + 8 < len && !Self::is_ident_byte(bytes[i + 8]))
            {
                i = Self::consume_cpp_operator(bytes, i + 8);
            } else {
                if bytes[i] == b'~' {
                    i += 1;
                }
                while i < len && Self::is_ident_byte(bytes[i]) {
                    i += 1;
                }
            }
            let end = i;

            // 闭包内嵌套具名符号时重置 has_closure_suffix。
            let token = &full[start..end];
            if !Self::is_ignored_keyword(token) {
                has_closure_suffix = false;
                segments.push((start as u16, end as u16));
            }

            // 跳过紧贴标识符的泛型/参数/块结构。
            while i < len {
                match bytes[i] {
                    b'<' => i = Self::skip_balanced(bytes, i, b'<', b'>'),
                    b'[' => i = Self::skip_balanced(bytes, i, b'[', b']'),
                    b'(' => i = Self::skip_balanced(bytes, i, b'(', b')'),
                    b'{' => i = Self::skip_balanced(bytes, i, b'{', b'}'),
                    _ => break,
                }
            }
        }

        has_closure_suffix
    }

    #[inline]
    fn consume_cpp_operator(bytes: &[u8], mut i: usize) -> usize {
        let len = bytes.len();
        while i < len && bytes[i] == b' ' {
            i += 1;
        }
        if i >= len {
            return i;
        }
        if i + 1 < len
            && ((bytes[i] == b'(' && bytes[i + 1] == b')')
                || (bytes[i] == b'[' && bytes[i + 1] == b']'))
        {
            return i + 2;
        }
        let op_start = i;
        while i < len {
            match bytes[i] {
                b':' if i + 1 < len && bytes[i + 1] == b':' => break,
                b'(' | b' ' => break,
                b'<' => {
                    if i == op_start {
                        i += 1;
                        if i < len {
                            if bytes[i] == b'<' {
                                i += 1;
                                if i < len && bytes[i] == b'=' {
                                    i += 1;
                                }
                            } else if bytes[i] == b'=' {
                                i += 1;
                                if i < len && bytes[i] == b'>' {
                                    i += 1;
                                }
                            }
                        }
                    }
                    break;
                }
                _ => i += 1,
            }
        }
        i
    }

    /// 用 `memchr2` 配平并越过括号区域。
    #[inline]
    fn skip_balanced(bytes: &[u8], mut i: usize, open: u8, close: u8) -> usize {
        let len = bytes.len();
        let mut depth = 0usize;
        while let Some(rel) = memchr2(open, close, &bytes[i..]) {
            i += rel;
            if bytes[i] == open {
                depth += 1;
            } else {
                // 忽略 `<fn() -> Ret>` 中的 `->`。
                if close == b'>' && i > 0 && bytes[i - 1] == b'-' {
                    i += 1;
                    continue;
                }
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            i += 1;
        }
        len
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::conf::anti_disassembly::AntiDisassemblyConfig;
    use crate::utils::conf::control_flow_entanglement::PredLevel;

    fn rule(path: &[&str], func: Option<&str>) -> TargetFuncRule {
        TargetFuncRule {
            func: func.map(String::from),
            path: path.iter().map(|&s| String::from(s)).collect(),
            passes: HashMap::new(),
            exclude: false,
            scope: DeclScope::Any,
        }
    }

    #[test]
    fn test_rust_fn() {
        let func = &[
            "_RNvNvNvCsd6AuMU2hSVg_4demo4main34___chunk_fn_5330808912240944689_71823___STATIC_HB2_1540182250",
            "__imp__RNvNvNtNtNtCs6pyUOHnsZyf_11lib_unknown6crypto4core2rp5rpp64s_6___MASK",
            "_RNvNvNtNtNtCs6pyUOHnsZyf_11lib_unknown6crypto4core3mix5mix644MULS",
            "_RNvNvNtNtNtCs8yVjgGcKdz0_6memchr4arch6x86_646memchr10memchr_raw2FN",
            "_RNvNvNvCsd6AuMU2hSVg_4demo4main34___chunk_fn_5330808912240944689_17123___STATIC_HB2_3678727133",
            "switch.table._RNvNtNtNtCskaZwRKfRSK3_3std3sys11personality3gcc24rust_eh_personality_impl",
            "_RNvNvNtNtCs6pyUOHnsZyf_11lib_unknown6crypto3mse14derive_r8_keys6PI_Q32",
            "anon.e88a446c5e09fa337d2383f77ab6944d.445",
            "_RNvNCNKNvNtNtCskaZwRKfRSK3_3std9panicking11panic_count17LOCAL_PANIC_COUNT0s_023___RUST_STD_INTERNAL_VAL",
        ];

        let r_demo_main = rule(&["demo", "main"], None);
        assert!(r_demo_main.matches(func[0]));
        assert!(r_demo_main.matches(func[4]));
        assert!(!r_demo_main.matches(func[1]));
        assert!(rule(&["demo", "main"], Some("__STATIC_HB2_1540182250")).matches(func[0]));

        let r_crypto = rule(&["lib_unknown", "crypto"], None);
        assert!(r_crypto.matches(func[1]));
        assert!(r_crypto.matches(func[2]));
        assert!(r_crypto.matches(func[6]));
        assert!(!r_crypto.matches(func[0]));

        assert!(rule(&["lib_unknown", "core", "rpp64"], Some("__MASK")).matches(func[1]));
        assert!(rule(&["lib_unknown", "mix", "mix64"], Some("MULS")).matches(func[2]));
        assert!(rule(&["lib_unknown", "mse", "derive_r8_keys"], Some("PI_Q32")).matches(func[6]));
        assert!(
            rule(
                &["memchr", "arch", "x86_64", "memchr", "memchr_raw"],
                Some("FN")
            )
            .matches(func[3])
        );
        assert!(rule(&["memchr", "memchr_raw"], None).matches(func[3]));
        assert!(
            rule(
                &["std", "sys", "personality", "gcc"],
                Some("rust_eh_personality_impl")
            )
            .matches(func[5])
        );
        assert!(rule(&["std", "personality"], None).matches(func[5]));
        assert!(rule(&["anon"], Some("445")).matches(func[7]));
        assert!(!r_crypto.matches(func[7]));
        assert!(
            rule(
                &["std", "panicking", "panic_count", "LOCAL_PANIC_COUNT"],
                Some("__RUST_STD_INTERNAL_VAL")
            )
            .matches(func[8])
        );
        assert!(
            rule(
                &["std", "panicking", "closure"],
                Some("__RUST_STD_INTERNAL_VAL")
            )
            .matches(func[8])
        );
        assert!(!rule(&["std", "constant"], None).matches(func[8]));

        let batch_rules = vec![r_demo_main, r_crypto];
        let matched_indices: Vec<usize> = func
            .iter()
            .enumerate()
            .filter_map(|(idx, &name)| {
                TargetFuncRule::matches_any(&batch_rules, name).then_some(idx)
            })
            .collect();
        assert_eq!(matched_indices, vec![0, 1, 2, 4, 6]);
    }

    #[test]
    fn test_rust_v0_complex_generics_and_monomorphization() {
        let btree_split = "_RNvMsU_NtNtNtCs1Xjjl6HmB4t_5alloc11collections5btree4nodeINtB5_6HandleINtB5_7NodeRefNtNtB5_6marker3MutyNtNtNtCs2eAofDMBLeW_5gimli4read6abbrev12AbbreviationNtB1m_4LeafENtB1m_2KVE15split_leaf_dataB1J_";
        assert!(
            rule(
                &["alloc", "collections", "btree", "node", "Handle"],
                Some("split_leaf_data")
            )
            .matches(btree_split)
        );
        assert!(rule(&["alloc", "btree", "Handle"], None).matches(btree_split));
        assert!(!rule(&["gimli", "read", "abbrev"], None).matches(btree_split));
        assert!(!rule(&["alloc", "NodeRef"], Some("split_leaf_data")).matches(btree_split));

        let option_map_or_else = "_RINvMNtCsVGna9UNWhe_4core6optionINtB3_6OptionReE11map_or_elseNtNtCs1Xjjl6HmB4t_5alloc6string6StringNCNvNtB11_3fmt6format0NvYeNtNtB11_6borrow7ToOwned8to_ownedECs6pyUOHnsZyf_11lib_unknown";
        assert!(
            rule(&["core", "option", "Option"], Some("map_or_else")).matches(option_map_or_else)
        );
        assert!(rule(&["core", "Option"], None).matches(option_map_or_else));
        assert!(!rule(&["alloc", "fmt", "format"], Some("closure")).matches(option_map_or_else));
        assert!(
            !rule(&["alloc", "borrow", "ToOwned"], Some("to_owned")).matches(option_map_or_else)
        );
        assert!(!rule(&["lib_unknown"], None).matches(option_map_or_else));

        let slice_ipnsort = "_RINvNtNtNtCsVGna9UNWhe_4core5slice4sort8unstable7ipnsortTjRNtNtCs2qr76hVOrIc_6object2pe11ImageSymbolENCINvMB6_SBS_20sort_unstable_by_keyjNCNvMs_NtNtNtNtCskaZwRKfRSK3_3std12backtrace_rs9symbolize5gimli4coffNtB2i_6Object5parse0E0EB2q_";
        assert!(
            rule(&["core", "slice", "sort", "unstable"], Some("ipnsort")).matches(slice_ipnsort)
        );
        assert!(rule(&["core", "slice", "sort"], None).matches(slice_ipnsort));
        assert!(!rule(&["object", "pe"], None).matches(slice_ipnsort));
        assert!(!rule(&["std", "backtrace_rs", "symbolize"], None).matches(slice_ipnsort));
        assert!(!rule(&["core", "slice"], Some("closure")).matches(slice_ipnsort));

        let chunk_closure_call_once = "_RNvYNCNvNvCsd6AuMU2hSVg_4demo4main34___chunk_fn_5330808912240944689_677s0_0INtNtNtCsVGna9UNWhe_4core3ops8function6FnOnceTQyyEE9call_onceB8_";
        assert!(rule(&["demo", "main"], None).matches(chunk_closure_call_once));
        assert!(rule(&["demo", "main", "closure"], None).matches(chunk_closure_call_once));
        assert!(
            rule(
                &[
                    "demo",
                    "main",
                    "__chunk_fn_5330808912240944689_677",
                    "closure",
                    "FnOnce"
                ],
                Some("call_once")
            )
            .matches(chunk_closure_call_once)
        );
        assert!(rule(&["demo", "main"], Some("call_once")).matches(chunk_closure_call_once));

        let ptr_drop_glue = "_RINvNtCsVGna9UNWhe_4core3ptr9drop_glueINtNvXsy_NtNtNtCs1Xjjl6HmB4t_5alloc11collections5btree3mapINtBJ_8IntoIterpppENtNtNtB4_3ops4drop4Drop4drop9DropGuardyINtNtB4_6result6ResultINtNtBP_4sync3ArcNtNtNtCs2eAofDMBLeW_5gimli4read6abbrev13AbbreviationsENtB39_5ErrorENtNtBP_5alloc6GlobalEECskaZwRKfRSK3_3std";
        assert!(rule(&["core", "ptr"], Some("drop_glue")).matches(ptr_drop_glue));
        assert!(rule(&["core", "ptr"], None).matches(ptr_drop_glue));
        assert!(!rule(&["alloc", "collections", "btree"], None).matches(ptr_drop_glue));
        assert!(!rule(&["core", "ptr"], Some("DropGuard")).matches(ptr_drop_glue));
    }

    #[test]
    fn test_rust_closures_and_traits() {
        let legacy_closure = "_ZN4demo4main28_$u7b$$u7b$closure$u7d$$u7d$17h1234567890abcdefE";
        let v0_closure = "_RNCNvCsd6AuMU2hSVg_4demo4main0";
        for &sym in &[legacy_closure, v0_closure] {
            assert!(rule(&["demo", "main"], Some("closure")).matches(sym));
            assert!(rule(&["demo", "main"], Some("{{closure}}")).matches(sym));
            assert!(rule(&["demo", "main"], None).matches(sym));
            assert!(rule(&["demo", "main", "closure"], None).matches(sym));
            assert!(!rule(&["demo"], Some("main")).matches(sym));
        }

        let trait_impl = "_RNvXCs1234_8my_crateNtB2_6ServerNtNtCs5678_4core3ops4Drop4drop";
        assert!(rule(&["my_crate", "Server", "Drop"], Some("drop")).matches(trait_impl));
        assert!(
            rule(&["mut", "my_crate", "Server", "as", "Drop"], Some("drop")).matches(trait_impl)
        );
    }

    #[test]
    fn test_cpp_itanium_and_msvc() {
        let std_sort = "_ZSt4sortIN9__gnu_cxx17__normal_iteratorIPiSt6vectorIiSaIiEEEEEvT_S7_";
        assert!(rule(&["std"], Some("sort")).matches(std_sort));

        let ctor = "_ZN3foo3BarC1Ev";
        let dtor = "_ZN3foo3BarD1Ev";
        assert!(rule(&["foo", "Bar"], Some("Bar")).matches(ctor));
        assert!(rule(&["foo", "Bar"], Some("~Bar")).matches(dtor));

        let op_lshift = "_ZN3foo3BarlsERSo";
        assert!(rule(&["foo", "Bar"], Some("operator<<")).matches(op_lshift));

        let op_call = "_ZNK3foo3BarclEi";
        assert!(rule(&["foo", "Bar"], Some("operator()")).matches(op_call));

        let msvc_sym = "?encrypt@AES@crypto@@QEAAXPEAE_K@Z";
        assert!(rule(&["crypto", "AES"], Some("encrypt")).matches(msvc_sym));
        assert!(rule(&["crypto"], None).matches(msvc_sym));
        assert!(!rule(&["AES", "crypto"], Some("encrypt")).matches(msvc_sym));
    }

    #[test]
    fn test_symbol_target_from_triple() {
        assert_eq!(
            SymbolTarget::from_triple("x86_64-pc-windows-msvc"),
            SymbolTarget::Coff
        );
        assert_eq!(
            SymbolTarget::from_triple("i686-pc-windows-gnu"),
            SymbolTarget::CoffX86
        );
        assert_eq!(
            SymbolTarget::from_triple("x86_64-apple-darwin"),
            SymbolTarget::MachO
        );
        assert_eq!(
            SymbolTarget::from_triple("aarch64-unknown-linux-gnu"),
            SymbolTarget::Elf
        );
        assert_eq!(
            SymbolTarget::from_triple("wasm32-unknown-unknown"),
            SymbolTarget::Wasm
        );
        // UEFI 与 Cygwin 使用 PE/COFF 目标文件格式。
        assert_eq!(
            SymbolTarget::from_triple("x86_64-unknown-uefi"),
            SymbolTarget::Coff
        );
        assert_eq!(
            SymbolTarget::from_triple("i686-unknown-uefi"),
            SymbolTarget::CoffX86
        );
        assert_eq!(
            SymbolTarget::from_triple("aarch64-unknown-uefi"),
            SymbolTarget::Coff
        );
        assert_eq!(
            SymbolTarget::from_triple("x86_64-pc-cygwin"),
            SymbolTarget::Coff
        );
        assert_eq!(
            SymbolTarget::from_triple("i686-pc-cygwin"),
            SymbolTarget::CoffX86
        );
        // 三元组大小写不敏感。
        assert_eq!(
            SymbolTarget::from_triple("X86_64-UNKNOWN-UEFI"),
            SymbolTarget::Coff
        );
        assert_eq!(SymbolTarget::from_triple(""), SymbolTarget::Unknown);
    }

    #[test]
    fn test_import_symbol_normalization() {
        let elf_versioned = ImportSymbol::new("foo@@GLIBC_2.2.5", SymbolTarget::Elf);
        assert_eq!(elf_versioned.lookup_name(), "foo");
        assert_eq!(elf_versioned.alt_name(), Some("foo@@GLIBC_2.2.5"));
        assert_eq!(elf_versioned.candidates().count(), 1);

        // ELF 非默认版本不盲目截断为 `foo`，避免解析到错误的默认版本符号。
        let elf_non_default = ImportSymbol::new("foo@GLIBC_2.2.5", SymbolTarget::Elf);
        assert_eq!(elf_non_default.lookup_name(), "foo@GLIBC_2.2.5");
        assert_eq!(elf_non_default.alt_name(), None);
        assert_eq!(elf_non_default.candidates().count(), 1);

        let elf_cpp = ImportSymbol::new("_ZN3foo3barEv", SymbolTarget::Elf);
        assert_eq!(elf_cpp.lookup_name(), "_ZN3foo3barEv");

        // Mach-O IR 符号名即 dlsym 逻辑名，不剥离前导下划线。
        for (raw, expected) in [
            ("_exit", "_exit"),
            ("exit", "exit"),
            ("__cxa_atexit", "__cxa_atexit"),
            ("malloc", "malloc"),
        ] {
            let sym = ImportSymbol::new(raw, SymbolTarget::MachO);
            assert_eq!(sym.lookup_name(), expected, "Mach-O 符号 {raw} 归一化错误");
            assert_eq!(sym.alt_name(), None);
            assert_eq!(sym.candidates().count(), 1);
            assert!(!sym.is_import_slot());
        }

        let macho_cpp = ImportSymbol::new("__ZN3foo3barEv", SymbolTarget::MachO);
        assert_eq!(macho_cpp.lookup_name(), "__ZN3foo3barEv");

        // `__imp_` / `__imp_load_` 仅在 COFF 生效。
        for target in [SymbolTarget::Elf, SymbolTarget::MachO, SymbolTarget::Wasm] {
            let imp = ImportSymbol::new("__imp_getenv", target);
            assert_eq!(imp.lookup_name(), "__imp_getenv");
            assert!(!imp.is_import_slot());
            assert_eq!(imp.form(), ImportForm::Plain);
            let delay = ImportSymbol::new("__imp_load_bar", target);
            assert_eq!(delay.lookup_name(), "__imp_load_bar");
            assert!(!delay.is_delay_load());
        }

        let coff_x64 = ImportSymbol::new("VirtualAlloc", SymbolTarget::Coff);
        assert_eq!(coff_x64.lookup_name(), "VirtualAlloc");
        assert_eq!(coff_x64.candidates().count(), 1);

        let coff_x86 = ImportSymbol::new("__imp__foo@12", SymbolTarget::CoffX86);
        assert_eq!(coff_x86.lookup_name(), "foo");
        assert_eq!(coff_x86.alt_name(), Some("_foo@12"));
        assert_eq!(coff_x86.candidates().count(), 2);
        assert!(coff_x86.is_import_slot());

        let delay = ImportSymbol::new("__imp_load_bar", SymbolTarget::Coff);
        assert_eq!(delay.lookup_name(), "bar");
        assert!(delay.is_delay_load());

        let msvc_cpp = ImportSymbol::new(
            "__imp_?encrypt@AES@crypto@@QEAAXPEAE_K@Z",
            SymbolTarget::Coff,
        );
        assert_eq!(msvc_cpp.lookup_name(), "?encrypt@AES@crypto@@QEAAXPEAE_K@Z");

        let no_mangle = ImportSymbol::new("\x01my_asm_label", SymbolTarget::Elf);
        assert_eq!(no_mangle.lookup_name(), "my_asm_label");
    }

    #[test]
    fn test_target_func_finalize_normalizes_whitespace() {
        let mut cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = " mix64 "
            path = [" demo "]

            [[rules]]
            func = "   "
            path = [" demo ", "   "]

            [[rules]]
            func = "   "
            path = ["   "]
            "#,
        )
        .expect("target_func 配置应当成功解析");

        cfg.finalize(&ControlFlowFlatteningConfig::default());

        assert_eq!(cfg.rules.len(), 2);
        assert_eq!(cfg.rules[0].func.as_deref(), Some("mix64"));
        assert_eq!(cfg.rules[0].path, vec!["demo".to_string()]);
        assert!(cfg.rules[0].matches("demo::mix64"));

        assert_eq!(cfg.rules[1].func, None);
        assert_eq!(cfg.rules[1].path, vec!["demo".to_string()]);
        assert!(cfg.rules[1].matches("demo::anything"));
    }

    #[test]
    fn test_parsed_sym_cache_reuses_entries() {
        let first = ParsedSym::parse_and_cache("demo::cache_probe");
        let second = ParsedSym::parse_and_cache("demo::cache_probe");
        assert!(Arc::ptr_eq(&first, &second));
        assert!(SYM_CACHE.len() <= SYM_CACHE_MAX_ENTRIES);
    }

    #[test]
    fn test_decide_import_scope_and_level() {
        let cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "VirtualAlloc"
            passes = { resolve_declare = { level = 3 } }
            scope = "import"

            [[rules]]
            func = "malloc"
            passes = { resolve_declare = {} }
            scope = "import"
            exclude = true

            [[rules]]
            func = "free"
            passes = { resolve_declare = { level = 0 } }
            scope = "definition"
            "#,
        )
        .expect("target_func 配置应当成功解析");

        let import_sym =
            FuncSymbol::new_import("VirtualAlloc", SymbolTarget::Coff, DeclKind::Import);
        let level_3 = PassRule::ResolveDeclare(ResolveDeclareRuleConfig { level: Some(3) });
        assert_eq!(
            cfg.decide_symbol(&import_sym, "resolve_declare"),
            TargetDecision::Explicit {
                config: Some(&level_3)
            }
        );

        let definition_sym =
            FuncSymbol::new_import("VirtualAlloc", SymbolTarget::Coff, DeclKind::Definition);
        // scope = import 的规则不会命中定义侧，未命中规则时交由 Pass 自身配置
        assert_eq!(
            cfg.decide_symbol(&definition_sym, "resolve_declare"),
            TargetDecision::Abstain
        );

        let excluded_import =
            FuncSymbol::new_import("malloc", SymbolTarget::Coff, DeclKind::Import);
        assert_eq!(
            cfg.decide_symbol(&excluded_import, "resolve_declare"),
            TargetDecision::Skip
        );

        let definition_only =
            FuncSymbol::new_import("free", SymbolTarget::Coff, DeclKind::Definition);
        let level_0 = PassRule::ResolveDeclare(ResolveDeclareRuleConfig { level: Some(0) });
        assert_eq!(
            cfg.decide_symbol(&definition_only, "resolve_declare"),
            TargetDecision::Explicit {
                config: Some(&level_0)
            }
        );

        let import_of_definition_rule =
            FuncSymbol::new_import("free", SymbolTarget::Coff, DeclKind::Import);
        assert_eq!(
            cfg.decide_symbol(&import_of_definition_rule, "resolve_declare"),
            TargetDecision::Abstain
        );

        let no_pass_cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "unknown_symbol"
            passes = { resolve_declare = { level = 1 } }
            "#,
        )
        .expect("target_func 配置应当成功解析");
        let other = FuncSymbol::new_import("other_symbol", SymbolTarget::Coff, DeclKind::Import);
        assert_eq!(
            no_pass_cfg.decide_symbol(&other, "resolve_declare"),
            TargetDecision::Abstain
        );
    }

    #[test]
    fn test_dedicated_include_separates_wildcard_rules() {
        let cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "generic_symbol"

            [[rules]]
            func = "dedicated_symbol"
            passes = { resolve_declare = {} }
            "#,
        )
        .expect("target_func 配置应当成功解析");

        let generic =
            FuncSymbol::new_import("generic_symbol", SymbolTarget::Coff, DeclKind::Import);
        assert!(!cfg.has_dedicated_include(&generic, "resolve_declare"));
        assert_eq!(
            cfg.decide_symbol(&generic, "resolve_declare"),
            TargetDecision::Explicit { config: None }
        );

        let dedicated =
            FuncSymbol::new_import("dedicated_symbol", SymbolTarget::Coff, DeclKind::Import);
        assert!(cfg.has_dedicated_include(&dedicated, "resolve_declare"));
        let default_rule = PassRule::ResolveDeclare(ResolveDeclareRuleConfig::default());
        assert_eq!(
            cfg.decide_symbol(&dedicated, "resolve_declare"),
            TargetDecision::Explicit {
                config: Some(&default_rule)
            }
        );
    }

    #[test]
    fn test_basic_block_split_rule_overrides_and_partial_fallback() {
        let cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "tuned"
            passes = { basic_block_split = {
                max_added_blocks = 12,
                split_pct = 40,
                skip_total_blocks = 64,
            } }

            [[rules]]
            func = "partial"
            passes = { basic_block_split = {
                split_pct = 25,
            } }
            "#,
        )
        .expect("BasicBlockSplit 规则配置应当成功解析");

        let base = BasicBlockSplitConfig::default();
        let decision = cfg.decide("tuned", "basic_block_split");
        let TargetDecision::Explicit {
            config: Some(PassRule::BasicBlockSplit(rule_cfg)),
        } = decision
        else {
            panic!("tuned 应命中 BasicBlockSplit 规则: {decision:?}");
        };
        let resolved = rule_cfg.resolve(&base);
        assert_eq!(resolved.max_added_blocks, 12);
        assert_eq!(resolved.split_pct, 40);
        assert_eq!(resolved.skip_total_blocks, 64);
        // 全局字段和未覆盖字段保持不变。
        assert_eq!(resolved.enabled, base.enabled);
        assert_eq!(resolved.other_pct, base.other_pct);

        let decision = cfg.decide("partial", "basic_block_split");
        let TargetDecision::Explicit {
            config: Some(PassRule::BasicBlockSplit(rule_cfg)),
        } = decision
        else {
            panic!("partial 应命中 BasicBlockSplit 规则: {decision:?}");
        };
        let resolved = rule_cfg.resolve(&base);
        assert_eq!(resolved.max_added_blocks, base.max_added_blocks);
        assert_eq!(resolved.split_pct, 25);
        assert_eq!(resolved.skip_total_blocks, base.skip_total_blocks);
    }

    #[test]
    fn test_control_flow_entanglement_rule_overrides_and_partial_fallback() {
        let cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "tuned"
            passes = { control_flow_entanglement = {
                skip_total_blocks = 64,
                uncond_pct = 80,
                pred_level = "heavy",
                real_block_pct = 50,
                cond_br_pct = 60,
                switch_pct = 50,
                invoke_pct = 30,
                twin_pct = 25,
            } }

            [[rules]]
            func = "partial"
            passes = { control_flow_entanglement = {
                pred_level = "mixed",
            } }
            "#,
        )
        .expect("ControlFlowEntanglement 规则配置应当成功解析");

        let base = ControlFlowEntanglementConfig::default();
        let decision = cfg.decide("tuned", "control_flow_entanglement");
        let TargetDecision::Explicit {
            config: Some(PassRule::ControlFlowEntanglement(rule_cfg)),
        } = decision
        else {
            panic!("tuned 应命中 ControlFlowEntanglement 规则: {decision:?}");
        };
        let resolved = rule_cfg.resolve(&base);
        assert_eq!(resolved.skip_total_blocks, 64);
        assert_eq!(resolved.uncond_pct, 80);
        assert_eq!(resolved.pred_level, PredLevel::Heavy);
        assert_eq!(resolved.real_block_pct, 50);
        assert_eq!(resolved.cond_br_pct, 60);
        assert_eq!(resolved.switch_pct, 50);
        assert_eq!(resolved.invoke_pct, 30);
        assert_eq!(resolved.twin_pct, 25);
        // 全局字段和未覆盖字段保持不变。
        assert_eq!(resolved.enabled, base.enabled);
        assert_eq!(resolved.other_pct, base.other_pct);

        let decision = cfg.decide("partial", "control_flow_entanglement");
        let TargetDecision::Explicit {
            config: Some(PassRule::ControlFlowEntanglement(rule_cfg)),
        } = decision
        else {
            panic!("partial 应命中 ControlFlowEntanglement 规则: {decision:?}");
        };
        let resolved = rule_cfg.resolve(&base);
        assert_eq!(resolved.pred_level, PredLevel::Mixed);
        assert_eq!(resolved.skip_total_blocks, base.skip_total_blocks);
        assert_eq!(resolved.real_block_pct, base.real_block_pct);
        assert_eq!(resolved.uncond_pct, base.uncond_pct);
        assert_eq!(resolved.cond_br_pct, base.cond_br_pct);
        assert_eq!(resolved.switch_pct, base.switch_pct);
        assert_eq!(resolved.invoke_pct, base.invoke_pct);
        assert_eq!(resolved.twin_pct, base.twin_pct);
    }

    #[test]
    fn test_multiple_passes_in_one_map_and_other_pass_skip() {
        let cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "multi"
            passes = {
                resolve_declare = { level = 2 },
                control_flow_entanglement = { pred_level = "medium" },
            }
            "#,
        )
        .expect("多 Pass 规则配置应当成功解析");

        let resolve_rule = PassRule::ResolveDeclare(ResolveDeclareRuleConfig { level: Some(2) });
        assert_eq!(
            cfg.decide("multi", "resolve_declare"),
            TargetDecision::Explicit {
                config: Some(&resolve_rule)
            }
        );

        let cfe_rule = PassRule::ControlFlowEntanglement(ControlFlowEntanglementRuleConfig {
            pred_level: Some(PredLevel::Medium),
            ..ControlFlowEntanglementRuleConfig::default()
        });
        assert_eq!(
            cfg.decide("multi", "control_flow_entanglement"),
            TargetDecision::Explicit {
                config: Some(&cfe_rule)
            }
        );
        assert_eq!(
            cfg.decide("multi", "SliceObfuscation"),
            TargetDecision::Skip
        );
    }

    #[test]
    fn test_empty_map_alias_and_config_validation() {
        let cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "empty_map"
            passes = {}

            [[rules]]
            func = "aliased"
            pass = { resolve_declare = {} }
            "#,
        )
        .expect("空 passes 表与 pass 别名应正常解析");
        assert_eq!(
            cfg.decide("empty_map", "basic_block_split"),
            TargetDecision::Explicit { config: None }
        );
        assert_eq!(
            cfg.decide("other_symbol", "basic_block_split"),
            TargetDecision::Abstain
        );
        assert!(matches!(
            cfg.decide("aliased", "resolve_declare"),
            TargetDecision::Explicit {
                config: Some(PassRule::ResolveDeclare(_))
            }
        ));

        // 拒绝非 map 的 passes、未知顶层字段、未知 Pass 键与专有配置未知字段。
        for raw in [
            r#"
            [[rules]]
            func = "old_list"
            pass = ["resolve_declare"]
            "#,
            r#"
            [[rules]]
            func = "old_level"
            passes = { resolve_declare = {} }
            level = 3
            "#,
            r#"
            [[rules]]
            func = "bad_pass"
            passes = { slice_obfuscation = {} }
            "#,
            r#"
            [[rules]]
            func = "bad_field"
            passes = { basic_block_split = { other_pct = 100 } }
            "#,
            r#"
            [[rules]]
            func = "legacy_bbs_field"
            passes = { basic_block_split = { pred_level = "fast" } }
            "#,
            r#"
            [[rules]]
            func = "bad_cfe_field"
            passes = { control_flow_entanglement = { other_pct = 100 } }
            "#,
            r#"
            [[rules]]
            func = "old_key"
            passes = { BasicBlockSplit = {} }
            "#,
            r#"
            [[rules]]
            func = "bad_anti_field"
            passes = { anti_disassembly = { enabled = true } }
            "#,
            r#"
            [[rules]]
            func = "legacy_anti_field"
            passes = { anti_disassembly = { max_sites_per_function = 1 } }
            "#,
            r#"
            [[rules]]
            func = "bad_mba_field"
            passes = { mixed_boolean_arithmetic = { enabled = true } }
            "#,
            r#"
            [[rules]]
            func = "removed_mba_field"
            passes = { mixed_boolean_arithmetic = { const_pct = 35 } }
            "#,
            r#"
            [[rules]]
            func = "removed_mba_weight"
            passes = { mixed_boolean_arithmetic = { add_xorand_weight = 50 } }
            "#,
            r#"
            [[rules]]
            func = "old_mba_key"
            passes = { instruction_substitute = {} }
            "#,
            r#"
            [[rules]]
            func = "short_mba_key"
            passes = { mba = {} }
            "#,
            r#"
            [[rules]]
            func = "bad_ae_field"
            passes = { affine_encoding = { enabled = true } }
            "#,
            r#"
            [[rules]]
            func = "unknown_ae_field"
            passes = { affine_encoding = { unknown_field = 1 } }
            "#,
        ] {
            assert!(
                toml::from_str::<TargetFuncConfig>(raw).is_err(),
                "应拒绝非法配置:\n{raw}"
            );
        }
    }

    #[test]
    fn test_anti_disassembly_rule_config_and_finalize() {
        let mut cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "tuned_anti"
            passes = { anti_disassembly = {
                insert_count_max = 2,
                insert_pct = 150,
                asm_count = 99,
                asm_garbage = 0,
            } }

            [[rules]]
            func = "entry_only_anti"
            passes = { anti_disassembly = { insert_count_max = 0 } }

            [[rules]]
            func = "wildcard_anti"
            "#,
        )
        .expect("anti_disassembly 规则配置应当成功解析");

        let base = AntiDisassemblyConfig::default();
        let decision = cfg.decide("tuned_anti", "anti_disassembly");
        let TargetDecision::Explicit {
            config: Some(PassRule::AntiDisassembly(rule_cfg)),
        } = decision
        else {
            panic!("tuned_anti 应命中 anti_disassembly 规则: {decision:?}");
        };
        let resolved = rule_cfg.resolve(&base);
        assert_eq!(resolved.insert_count_max, 2);
        assert_eq!(resolved.insert_pct, 150);
        assert_eq!(resolved.asm_count, 99);
        assert_eq!(resolved.asm_garbage, 0);

        cfg.finalize(&ControlFlowFlatteningConfig::default());
        let rule_cfg = cfg.rules[0]
            .passes
            .get("anti_disassembly")
            .and_then(PassRule::as_anti_disassembly)
            .expect("存在 anti_disassembly 规则");
        assert_eq!(rule_cfg.insert_count_max, Some(2));
        assert_eq!(rule_cfg.insert_pct, Some(100));
        assert_eq!(rule_cfg.asm_count, Some(8));
        assert_eq!(rule_cfg.asm_garbage, Some(1));

        let entry_only = cfg.rules[1]
            .passes
            .get("anti_disassembly")
            .and_then(PassRule::as_anti_disassembly)
            .expect("存在 entry_only anti_disassembly 规则");
        assert_eq!(entry_only.insert_count_max, Some(0));

        let decision = cfg.decide("wildcard_anti", "anti_disassembly");
        assert_eq!(decision, TargetDecision::Explicit { config: None });
    }

    #[test]
    fn test_mixed_boolean_arithmetic_rule_config_and_finalize() {
        let mut cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "tuned_mba"
            passes = { mixed_boolean_arithmetic = {
                skip_total_insts = 0,
                max_replaced_insts = 0,
                inst_pct = 150,
                simd_enabled = false,
                poison_refinement_enabled = false,
            } }

            [[rules]]
            func = "wildcard_mba"
            "#,
        )
        .expect("mixed_boolean_arithmetic 规则配置应当成功解析");

        let base =
            crate::utils::conf::mixed_boolean_arithmetic::MixedBooleanArithmeticConfig::default();
        let decision = cfg.decide("tuned_mba", "mixed_boolean_arithmetic");
        let TargetDecision::Explicit {
            config: Some(PassRule::MixedBooleanArithmetic(rule_cfg)),
        } = decision
        else {
            panic!("tuned_mba 应命中 mixed_boolean_arithmetic 规则: {decision:?}");
        };
        let resolved = rule_cfg.resolve(&base);
        assert_eq!(resolved.skip_total_insts, 0);
        assert_eq!(resolved.max_replaced_insts, 0);
        assert_eq!(resolved.inst_pct, 150);
        assert!(!resolved.simd_enabled);
        assert!(!resolved.poison_refinement_enabled);

        cfg.finalize(&ControlFlowFlatteningConfig::default());
        let rule_cfg = cfg.rules[0]
            .passes
            .get("mixed_boolean_arithmetic")
            .and_then(PassRule::as_mixed_boolean_arithmetic)
            .expect("存在 mixed_boolean_arithmetic 规则");
        assert_eq!(rule_cfg.skip_total_insts, Some(0));
        assert_eq!(rule_cfg.max_replaced_insts, Some(1));
        assert_eq!(rule_cfg.inst_pct, Some(100));
        assert_eq!(rule_cfg.simd_enabled, Some(false));
        assert_eq!(rule_cfg.poison_refinement_enabled, Some(false));

        let decision = cfg.decide("wildcard_mba", "mixed_boolean_arithmetic");
        assert_eq!(decision, TargetDecision::Explicit { config: None });
    }

    #[test]
    fn test_affine_encoding_rule_config_and_finalize() {
        let mut cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "tuned_ae"
            passes = { affine_encoding = {
                skip_total_insts = 0,
                max_replaced_insts = 0,
                encode_pct = 150,
                rekey_pct = 120,
            } }

            [[rules]]
            func = "wildcard_ae"
            "#,
        )
        .expect("affine_encoding 规则配置应当成功解析");

        let base = crate::utils::conf::affine_encoding::AffineEncodingConfig::default();
        let decision = cfg.decide("tuned_ae", "affine_encoding");
        let TargetDecision::Explicit {
            config: Some(PassRule::AffineEncoding(rule_cfg)),
        } = decision
        else {
            panic!("tuned_ae 应命中 affine_encoding 规则: {decision:?}");
        };
        let resolved = rule_cfg.resolve(&base);
        assert_eq!(resolved.skip_total_insts, 0);
        assert_eq!(resolved.max_replaced_insts, 0);
        assert_eq!(resolved.encode_pct, 150);
        assert_eq!(resolved.rekey_pct, 120);

        cfg.finalize(&ControlFlowFlatteningConfig::default());
        let rule_cfg = cfg.rules[0]
            .passes
            .get("affine_encoding")
            .and_then(PassRule::as_affine_encoding)
            .expect("存在 affine_encoding 规则");
        assert_eq!(rule_cfg.skip_total_insts, Some(0));
        assert_eq!(rule_cfg.max_replaced_insts, Some(1));
        assert_eq!(rule_cfg.encode_pct, Some(100));
        assert_eq!(rule_cfg.rekey_pct, Some(100));

        let decision = cfg.decide("wildcard_ae", "affine_encoding");
        assert_eq!(decision, TargetDecision::Explicit { config: None });
    }

    #[test]
    fn test_finalize_clamps_rule_configs() {
        let mut cfg: TargetFuncConfig = toml::from_str(
            r#"
            [[rules]]
            func = "clamp"
            passes = {
                resolve_declare = { level = 9 },
                basic_block_split = {
                    split_pct = 150,
                },
                control_flow_entanglement = {
                    uncond_pct = 150,
                    real_block_pct = 150,
                    cond_br_pct = 150,
                    switch_pct = 150,
                    invoke_pct = 150,
                    twin_pct = 150,
                },
            }

            [[rules]]
            func = "uncond_pct"
            passes = { control_flow_entanglement = { uncond_pct = 35 } }
            "#,
        )
        .expect("规则配置应当成功解析");

        cfg.finalize(&ControlFlowFlatteningConfig::default());

        let clamp = &cfg.rules[0];
        let resolve = clamp
            .passes
            .get("resolve_declare")
            .and_then(PassRule::as_resolve_declare)
            .expect("存在 resolve_declare 规则");
        assert_eq!(resolve.level, Some(3));

        let bbs = clamp
            .passes
            .get("basic_block_split")
            .and_then(PassRule::as_basic_block_split)
            .expect("存在 BasicBlockSplit 规则");
        assert_eq!(bbs.split_pct, Some(100));

        let cfe = clamp
            .passes
            .get("control_flow_entanglement")
            .and_then(PassRule::as_control_flow_entanglement)
            .expect("存在 ControlFlowEntanglement 规则");
        assert_eq!(cfe.uncond_pct, Some(100));
        assert_eq!(cfe.real_block_pct, Some(100));
        assert_eq!(cfe.cond_br_pct, Some(100));
        assert_eq!(cfe.switch_pct, Some(100));
        assert_eq!(cfe.invoke_pct, Some(100));
        assert_eq!(cfe.twin_pct, Some(100));

        let cfe = cfg.rules[1]
            .passes
            .get("control_flow_entanglement")
            .and_then(PassRule::as_control_flow_entanglement)
            .expect("存在 ControlFlowEntanglement 规则");
        assert_eq!(cfe.uncond_pct, Some(35));
    }
}
