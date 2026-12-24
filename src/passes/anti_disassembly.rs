// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/anti_disassembly.rs

//! 反反汇编 Pass：编译 `anti_disassembly!` 模板函数并插入调用，
//! 由后续原生 `AlwaysInlinerPass` 内联到目标函数，再由 `GlobalDCEPass`
//! 清理已无引用的模板函数；配置见 `[anti_disassembly]` 与 `docs/passes/anti_disassembly.md`。

use std::collections::{BTreeMap, HashSet};
use std::ffi::c_char;

use lib_unknown::rand::core::{random_range, shuffle};
use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::context::ContextRef;
use llvm_pass::inkwell::memory_buffer::MemoryBuffer;
use llvm_pass::inkwell::module::{Linkage, Module};
use llvm_pass::inkwell::values::{AsValueRef, CallSiteValue, FunctionValue, InstructionValue};
use llvm_pass::llvm_sys::core::{
    LLVMAliasGetAliasee, LLVMGetCalledValue, LLVMGetInstructionOpcode, LLVMGetModuleContext,
    LLVMGetNamedGlobalAlias, LLVMGetTailCallKind, LLVMGetTypeKind, LLVMIsAFunction,
    LLVMIsAInlineAsm, LLVMSetLinkage, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::LLVMValueRef;
use llvm_pass::llvm_sys::{LLVMLinkage, LLVMOpcode, LLVMTailCallKind, LLVMTypeKind};
use llvm_pass::{ModulePass, ModuleRef, PreservedAnalyses};

use crate::utils::conf::CONFIG;
use crate::utils::conf::anti_disassembly::AntiDisassemblyConfig;
use crate::utils::conf::target_func::{FuncSymbol, PassRule, TargetDecision};
use crate::utils::ir_utils::{
    FuncletCache, LinkOptions, anti_disassembly_markers_ir, build_funclet_call,
    instruction_has_token, link_ir_to_module, rs2ir_effective_target,
};
use crate::{pdebug, perror, pinfo, pwarn};

pub const PASS_NAME: &str = "AntiDisassembly";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "anti_disassembly";
/// 模块级模板池上限：相同 (asm_count, asm_garbage) 的注入点复用同一份模板，
/// 避免每站点独立编译临时函数导致编译时间与代码体积线性膨胀。
const MAX_TEMPLATE_POOL: usize = 16;

struct PlannedSite {
    /// 直接持有规划期函数原始句柄，避免非 UTF-8 符号名经 lossy 转换后回查失败或误命中；
    /// 原始引用不携带 Rust 借用生命周期，跨模板链接后仍指向同一模块对象。
    func_ref: LLVMValueRef,
    block_index: usize,
    /// 仅用于日志展示（lossy 名称）。
    func_name: String,
    /// 入口块注入点：无条件插入到函数入口区域；其余为中间额外注入点。
    is_entry: bool,
}

/// rs2ir 实际编译目标架构是否与模块目标架构一致。
fn target_arch_matches(module_arch: &str, effective_target: Option<&str>) -> bool {
    match effective_target {
        Some(triple) => arch_from_triple(triple) == Some(module_arch),
        None => {
            let host_arch = match std::env::consts::ARCH {
                "x86_64" => Some("x86_64"),
                "x86" => Some("x86"),
                "aarch64" => Some("aarch64"),
                _ => None,
            };
            host_arch == Some(module_arch)
        }
    }
}

fn arch_from_triple(triple: &str) -> Option<&'static str> {
    match triple.split('-').next().unwrap_or("") {
        // x86_64h 是 Apple Haswell 微架构名，ISA 与 x86_64 相同。
        "x86_64" | "x86_64h" => Some("x86_64"),
        "x86" | "i386" | "i486" | "i586" | "i686" => Some("x86"),
        // LLVM 在 Apple 平台使用 `arm64-*` 三元组别名表示 AArch64。
        "aarch64" | "arm64" => Some("aarch64"),
        _ => None,
    }
}

/// 已知但无法安全归一化的架构别名及原因；保留拒绝而不是静默映射。
fn arch_reject_reason(triple: &str) -> Option<&'static str> {
    match triple.split('-').next().unwrap_or("") {
        "aarch64_be" => Some("大端 AArch64 的字节序与模板生成的汇编不一致"),
        "arm64e" => Some("arm64e 使用指针认证 (PAC) ABI，模板未经验证"),
        "arm64_32" => Some("arm64_32 为 ILP32 ABI，指针宽度与模板不一致"),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InjectionSiteKind {
    Entry,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockRejectReason {
    EmptyBlock,
    MissingTerminator,
    EntryLandingPad,
    TokenValue,
    UnsupportedTerminator(&'static str),
}

impl BlockRejectReason {
    fn label(self) -> &'static str {
        match self {
            Self::EmptyBlock => "入口/基本块为空",
            Self::MissingTerminator => "基本块缺少终结符",
            Self::EntryLandingPad => "入口块包含 landingpad",
            Self::TokenValue => "包含 token 型指令",
            Self::UnsupportedTerminator(name) => name,
        }
    }
}

fn unsupported_terminator_name(opcode: LLVMOpcode) -> Option<&'static str> {
    match opcode {
        LLVMOpcode::LLVMCatchSwitch => Some("catchswitch"),
        LLVMOpcode::LLVMCleanupRet => Some("cleanupret"),
        LLVMOpcode::LLVMCatchRet => Some("catchret"),
        LLVMOpcode::LLVMResume => Some("resume"),
        LLVMOpcode::LLVMIndirectBr => Some("indirectbr"),
        LLVMOpcode::LLVMCallBr => Some("callbr"),
        _ => None,
    }
}

/// 检查基本块是否适合插入模板调用。
///
/// `invoke` 允许作为终结符：入口注入与中间注入都位于 `invoke` 之前，
/// 且插入的模板调用在调用点与模板函数上都强制 `nounwind`，不会改变异常边。
/// 中间注入允许 `landingpad` 块（插在其后）、`musttail`（插在其前）以及
/// `indirectbr` / `callbr` 终结符（插在其前）；入口注入仍保守拒绝后两者。
fn check_block_for_injection(
    bb: BasicBlock<'_>,
    kind: InjectionSiteKind,
) -> Result<(), BlockRejectReason> {
    if bb.get_first_instruction().is_none() {
        return Err(BlockRejectReason::EmptyBlock);
    }

    for inst in bb.get_instructions() {
        let raw = inst.as_value_ref();
        // SAFETY: inst 是当前基本块内的存活指令。
        let opcode = unsafe { LLVMGetInstructionOpcode(raw) };
        // landingpad 允许前导 PHI，必须扫描块内所有指令而非只看首条。
        if opcode == LLVMOpcode::LLVMLandingPad && kind == InjectionSiteKind::Entry {
            return Err(BlockRejectReason::EntryLandingPad);
        }
        // SAFETY: raw 是当前块内存活指令；只读查询其类型类别，不修改 IR。
        if unsafe { LLVMGetTypeKind(LLVMTypeOf(raw)) } == LLVMTypeKind::LLVMTokenTypeKind
            || instruction_has_token(inst)
        {
            return Err(BlockRejectReason::TokenValue);
        }
    }

    let Some(terminator) = bb.get_terminator() else {
        return Err(BlockRejectReason::MissingTerminator);
    };
    // SAFETY: terminator 是当前基本块的存活终结符。
    let opcode = unsafe { LLVMGetInstructionOpcode(terminator.as_value_ref()) };
    match opcode {
        LLVMOpcode::LLVMIndirectBr | LLVMOpcode::LLVMCallBr => {
            if kind == InjectionSiteKind::Entry {
                Err(BlockRejectReason::UnsupportedTerminator(
                    unsupported_terminator_name(opcode).unwrap_or("unsupported terminator"),
                ))
            } else {
                Ok(())
            }
        }
        _ => match unsupported_terminator_name(opcode) {
            Some(name) => Err(BlockRejectReason::UnsupportedTerminator(name)),
            None => Ok(()),
        },
    }
}

/// 中间注入点：`musttail` 调用之前（保持其与 `ret` 相邻），否则终结符之前。
fn middle_insert_before(bb: BasicBlock<'_>) -> Option<InstructionValue<'_>> {
    for inst in bb.get_instructions() {
        let raw = inst.as_value_ref();
        // SAFETY: inst 是当前基本块内的存活指令。
        if unsafe { LLVMGetInstructionOpcode(raw) } == LLVMOpcode::LLVMCall
            // SAFETY: 同一存活调用候选指令；只读查询尾调用类别。
            && unsafe { LLVMGetTailCallKind(raw) } == LLVMTailCallKind::LLVMTailCallKindMustTail
        {
            return Some(inst);
        }
    }
    bb.get_terminator()
}

fn function_has_enum_attribute(func: FunctionValue<'_>, name: &str) -> bool {
    let kind = Attribute::get_named_enum_kind_id(name);
    func.get_enum_attribute(AttributeLoc::Function, kind)
        .is_some()
}

/// 将模板名解析为可调用的规范函数。
///
/// 完全相同的模板可能被 rustc 的 O3+LTO 管线经 LLVM MergeFunctions 合并为一个
/// 函数 + `GlobalAlias`；此时其中一个名字不再是 Function，需要跟随 alias
/// 取回规范函数。
fn resolve_marker_function<'ctx>(module: &Module<'ctx>, name: &str) -> Option<FunctionValue<'ctx>> {
    if let Some(func) = module.get_function(name) {
        return Some(func);
    }
    // SAFETY: name 为合法 UTF-8 字节串；LLVMGetNamedGlobalAlias 只读查询模块符号表。
    let alias_ref = unsafe {
        LLVMGetNamedGlobalAlias(
            module.as_mut_ptr(),
            name.as_ptr() as *const c_char,
            name.len(),
        )
    };
    if alias_ref.is_null() {
        return None;
    }
    // SAFETY: alias_ref 是模块中存活的 GlobalAlias，读取其 aliasee 只读。
    let aliasee = unsafe { LLVMAliasGetAliasee(alias_ref) };
    // SAFETY: aliasee 非空时来自存活 alias 的指向值；只读判定其是否为函数。
    if aliasee.is_null() || unsafe { LLVMIsAFunction(aliasee) }.is_null() {
        return None;
    }
    // SAFETY: aliasee 已确认是模块中存活的 Function 值。
    unsafe { FunctionValue::new(aliasee) }
}

/// 将合并产生的模板别名设为 internal，避免导出并交给后续 GlobalDCE 清理。
fn internalize_marker_alias(module: &Module<'_>, name: &str) {
    // SAFETY: name 为合法 UTF-8 字节串；LLVMGetNamedGlobalAlias 只读查询模块符号表，
    // LLVMSetLinkage 仅修改查到的存活 GlobalAlias 的 linkage。
    unsafe {
        let alias_ref = LLVMGetNamedGlobalAlias(
            module.as_mut_ptr(),
            name.as_ptr() as *const c_char,
            name.len(),
        );
        if !alias_ref.is_null() {
            LLVMSetLinkage(alias_ref, LLVMLinkage::LLVMInternalLinkage);
        }
    }
}

/// 解析模板 IR 并结构化检查是否真的包含内联汇编调用。
///
/// 不能依赖 IR 文本片段（如 "asm sideeffect"）：不同 LLVM 版本的打印格式
/// 可能变化，而 `InlineAsm` 被调值是稳定的结构特征。
fn marker_ir_contains_inline_asm(context: &ContextRef<'_>, marker_ir: &str) -> bool {
    let buffer = MemoryBuffer::create_from_memory_range_copy(
        marker_ir.as_bytes(),
        "anti_disassembly_markers",
    );
    let Ok(marker_module) = context.create_module_from_ir(buffer) else {
        return false;
    };
    for func in marker_module.get_functions() {
        for bb in func.get_basic_blocks() {
            for inst in bb.get_instructions() {
                let raw = inst.as_value_ref();
                // SAFETY: inst 是解析出的模板模块内的存活指令。
                unsafe {
                    if LLVMGetInstructionOpcode(raw) == LLVMOpcode::LLVMCall
                        && !LLVMIsAInlineAsm(LLVMGetCalledValue(raw)).is_null()
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

pub struct AntiDisassemblyPass;

impl ModulePass for AntiDisassemblyPass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.anti_disassembly;
        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        let (triple_str, arch) = {
            let inkwell_module = module.as_inkwell();
            let m = &*inkwell_module;
            let triple = m.get_triple();
            let triple_str = triple.as_str().to_str().unwrap_or("").to_owned();
            let arch = arch_from_triple(&triple_str);
            (triple_str, arch)
        };
        let Some(arch) = arch else {
            match arch_reject_reason(&triple_str) {
                Some(reason) => pwarn!(
                    tag,
                    module,
                    "目标架构 '{}' 无法归一化为受支持架构（{}），跳过 anti-disassembly 注入。",
                    triple_str,
                    reason
                ),
                None => pwarn!(
                    tag,
                    module,
                    "目标架构 '{}' 不支持 anti-disassembly 注入，跳过。",
                    triple_str
                ),
            }
            return PreservedAnalyses::All;
        };
        let effective_target = rs2ir_effective_target();
        if !target_arch_matches(arch, effective_target.as_deref()) {
            perror!(
                tag,
                module,
                "模块目标架构 ({}) 与 rs2ir 编译目标 ({}) 不一致，跳过 anti-disassembly 注入以避免空模板或错误架构汇编。",
                arch,
                effective_target.as_deref().unwrap_or("host")
            );
            return PreservedAnalyses::All;
        }

        let mut sites: Vec<PlannedSite> = Vec::new();
        let mut marker_specs: Vec<(u8, u8)> = Vec::new();
        let mut entry_reject_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        {
            let inkwell_module = module.as_inkwell();
            let m = &*inkwell_module;
            for func in m.get_functions() {
                if func.as_global_value().is_declaration() || func.count_basic_blocks() == 0 {
                    continue;
                }
                let func_name = func.get_name().to_string_lossy().into_owned();
                if function_has_enum_attribute(func, "naked")
                    || function_has_enum_attribute(func, "returns_twice")
                {
                    pdebug!(
                        tag,
                        module,
                        "函数 {} 带有 naked/returns_twice 属性，跳过。",
                        func_name
                    );
                    continue;
                }
                let decision = CONFIG
                    .target_func
                    .decide_symbol(&FuncSymbol::new(&func_name), RULE_NAME);
                let effective_cfg = match decision {
                    TargetDecision::Skip => continue,
                    TargetDecision::Explicit { config } => config
                        .and_then(PassRule::as_anti_disassembly)
                        .map_or_else(|| cfg.clone(), |rule| rule.resolve(cfg)),
                    TargetDecision::Abstain => {
                        if random_range(1..=100u8) > cfg.other_pct {
                            continue;
                        }
                        cfg.clone()
                    }
                };

                let blocks = func.get_basic_blocks();
                let Some(entry_block) = blocks.first().copied() else {
                    continue;
                };
                match check_block_for_injection(entry_block, InjectionSiteKind::Entry) {
                    Ok(()) => {
                        // 被选中的函数入口始终注入，不受 insert_count_max / insert_pct 影响。
                        sites.push(PlannedSite {
                            func_ref: func.as_value_ref(),
                            block_index: 0,
                            func_name: func_name.clone(),
                            is_entry: true,
                        });
                        marker_specs.push((effective_cfg.asm_count, effective_cfg.asm_garbage));
                    }
                    Err(reason) => {
                        *entry_reject_counts.entry(reason.label()).or_default() += 1;
                        if effective_cfg.entry_required {
                            pwarn!(
                                tag,
                                module,
                                "函数 {} 的入口块不满足 anti-disassembly 注入安全条件，已跳过整函数（原因：{}）。",
                                func_name,
                                reason.label()
                            );
                            continue;
                        }
                        pdebug!(
                            tag,
                            module,
                            "函数 {} 的入口块不满足注入条件（原因：{}），entry_required = false：无入口保护，仅尝试中间注入。",
                            func_name,
                            reason.label()
                        );
                    }
                }

                // 入口之外的中间注入点按概率与数量预算追加。
                if effective_cfg.insert_count_max > 0
                    && random_range(1..=100u8) <= effective_cfg.insert_pct
                {
                    let mut candidates: Vec<usize> = blocks
                        .iter()
                        .enumerate()
                        .skip(1)
                        .filter(|(_, bb)| {
                            check_block_for_injection(**bb, InjectionSiteKind::Middle).is_ok()
                        })
                        .map(|(block_index, _)| block_index)
                        .collect();
                    if !candidates.is_empty() {
                        candidates = shuffle(candidates);
                        candidates.truncate(effective_cfg.insert_count_max);
                        for block_index in candidates {
                            sites.push(PlannedSite {
                                func_ref: func.as_value_ref(),
                                block_index,
                                func_name: func_name.clone(),
                                is_entry: false,
                            });
                            marker_specs.push((effective_cfg.asm_count, effective_cfg.asm_garbage));
                        }
                    }
                }
            }
        }
        if !entry_reject_counts.is_empty() {
            let summary = entry_reject_counts
                .iter()
                .map(|(reason, count)| format!("{reason}={count}"))
                .collect::<Vec<_>>()
                .join(", ");
            pdebug!(tag, module, "入口块安全检查跳过统计：{}", summary);
        }

        if sites.is_empty() {
            pdebug!(tag, module, "没有可注入的目标函数，跳过。");
            return PreservedAnalyses::All;
        }

        // 模板池：相同 (asm_count, asm_garbage) 复用同一份模板，超出模块预算的规格
        // 确定性回退到池内已有模板（只影响 gadget 规模，不影响注入位置）。
        let mut template_pool: Vec<(u8, u8)> = Vec::new();
        for spec in &marker_specs {
            if !template_pool.contains(spec) {
                if template_pool.len() >= MAX_TEMPLATE_POOL {
                    break;
                }
                template_pool.push(*spec);
            }
        }
        let site_template_indices: Vec<usize> = marker_specs
            .iter()
            .map(|spec| {
                template_pool
                    .iter()
                    .position(|s| s == spec)
                    .unwrap_or_else(|| {
                        (usize::from(spec.0) * 31 + usize::from(spec.1)) % template_pool.len()
                    })
            })
            .collect();

        let (marker_ir, marker_names) = match anti_disassembly_markers_ir(arch, &template_pool) {
            Ok(result) => result,
            Err(err) => {
                perror!(tag, module, "生成 anti-disassembly 模板失败: {}", err);
                return PreservedAnalyses::All;
            }
        };
        let has_inline_asm = {
            let inkwell_module = module.as_inkwell();
            let m = &*inkwell_module;
            marker_ir_contains_inline_asm(&m.get_context(), &marker_ir)
        };
        if !has_inline_asm {
            perror!(
                tag,
                module,
                "生成的 anti-disassembly 模板不含内联汇编（可能目标架构不匹配），跳过注入。"
            );
            return PreservedAnalyses::All;
        }
        pdebug!(
            tag,
            module,
            "anti-disassembly 模板池：{} 份模板覆盖 {} 个注入点。",
            template_pool.len(),
            marker_specs.len()
        );

        {
            let inkwell_module = module.as_inkwell();
            if let Err(err) =
                link_ir_to_module(&inkwell_module, marker_ir, LinkOptions::INTERNALIZE)
            {
                perror!(tag, module, "链接 anti-disassembly 模板失败: {}", err);
                return PreservedAnalyses::All;
            }
        }

        // 模板可能被 MergeFunctions 合并为 alias：解析出规范函数并在该函数上设置
        // 属性与 internal 链接。直接遍历 marker 名称查函数，不经过 module.for_each_function
        // 与 func.name()，避免模块中存在非 UTF-8 函数名时触发字符串假设问题。
        {
            let inkwell_module = module.as_inkwell();
            let m = &*inkwell_module;
            let ctx = m.get_context();
            let marker_nounwind =
                ctx.create_enum_attribute(Attribute::get_named_enum_kind_id("nounwind"), 0);
            let alwaysinline_attr =
                ctx.create_enum_attribute(Attribute::get_named_enum_kind_id("alwaysinline"), 0);
            let noinline_kind = Attribute::get_named_enum_kind_id("noinline");
            let mut resolved_funcs: Vec<FunctionValue<'_>> = Vec::new();
            let mut seen_refs: HashSet<usize> = HashSet::new();
            for marker_name in &marker_names {
                internalize_marker_alias(m, marker_name);
                if let Some(func) = resolve_marker_function(m, marker_name)
                    && seen_refs.insert(func.as_value_ref() as usize)
                {
                    resolved_funcs.push(func);
                }
            }
            for func in resolved_funcs {
                // 临时工程函数自带的 target-cpu / tune-cpu / target-features 可能与宿主
                // 函数属性不一致，导致 AlwaysInliner 因目标属性不兼容而拒绝内联。
                func.remove_string_attribute(AttributeLoc::Function, "target-cpu");
                func.remove_string_attribute(AttributeLoc::Function, "target-features");
                func.remove_string_attribute(AttributeLoc::Function, "tune-cpu");
                // 允许向以 invoke 终结的块注入的前提：模板函数保证不 unwind。
                func.add_attribute(AttributeLoc::Function, marker_nounwind);
                if noinline_kind != 0 {
                    func.remove_enum_attribute(AttributeLoc::Function, noinline_kind);
                }
                func.add_attribute(AttributeLoc::Function, alwaysinline_attr);
                func.set_linkage(Linkage::Internal);
            }
        }

        {
            let inkwell_module = module.as_inkwell();
            let m = &*inkwell_module;
            let ctx = m.get_context();
            let call_nounwind =
                ctx.create_enum_attribute(Attribute::get_named_enum_kind_id("nounwind"), 0);
            // SAFETY: m 是当前存活的宿主模块；只读获取其上下文指针。
            let ctx_ref = unsafe { LLVMGetModuleContext(m.as_mut_ptr()) };
            let mut funclet_cache = FuncletCache::default();
            let mut inserted_site_count = 0usize;
            let mut inserted_func_refs: HashSet<usize> = HashSet::new();
            for (site, &template_index) in sites.iter().zip(site_template_indices.iter()) {
                // SAFETY: func_ref 来自本模块规划期存活函数，模板链接不会销毁既有 Function。
                let Some(func) = (unsafe { FunctionValue::new(site.func_ref) }) else {
                    perror!(tag, module, "目标函数句柄失效，跳过该注入点");
                    continue;
                };
                let blocks = func.get_basic_blocks();
                let Some(block) = blocks.get(site.block_index).copied() else {
                    perror!(
                        tag,
                        module,
                        "目标函数 {} 基本块索引 {} 越界，跳过该注入点",
                        site.func_name,
                        site.block_index
                    );
                    continue;
                };
                let Some(marker_name) = marker_names.get(template_index) else {
                    perror!(
                        tag,
                        module,
                        "模板索引 {} 越界，跳过该注入点",
                        template_index
                    );
                    continue;
                };
                let Some(marker) = resolve_marker_function(m, marker_name) else {
                    perror!(
                        tag,
                        module,
                        "模板函数 {} 未找到（可能已被合并或清理），跳过该注入点",
                        marker_name
                    );
                    continue;
                };
                let insert_before = if site.is_entry {
                    // 入口注入到入口块开头（跳过 PHI 与前导静态 alloca）。
                    block.get_instructions().find(|inst| {
                        // SAFETY: inst 是当前目标函数块内存活指令；只读查询 opcode。
                        let opcode = unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) };
                        !matches!(opcode, LLVMOpcode::LLVMPHI | LLVMOpcode::LLVMAlloca)
                    })
                } else {
                    middle_insert_before(block)
                };
                let Some(insert_before) = insert_before else {
                    perror!(
                        tag,
                        module,
                        "目标函数 {} 基本块没有可插入指令，跳过该注入点",
                        site.func_name
                    );
                    continue;
                };
                // funclet 内的调用必须携带 "funclet" operand bundle，否则 IR 非法；
                // build_funclet_call 按块所属 pad 自动补齐。
                // SAFETY: marker 与 insert_before 均为当前模块内存活值，block 属于同一函数。
                let Some(call_ref) = (unsafe {
                    build_funclet_call(
                        ctx_ref,
                        marker.as_value_ref(),
                        insert_before.as_value_ref(),
                        block.as_mut_ptr(),
                        &mut funclet_cache,
                        c"anti_disassembly",
                    )
                }) else {
                    perror!(
                        tag,
                        module,
                        "在目标函数 {} 中插入 anti-disassembly 模板调用失败，跳过该注入点",
                        site.func_name
                    );
                    continue;
                };
                // SAFETY: call_ref 是刚插入的存活调用指令。
                let call_site = unsafe { CallSiteValue::new(call_ref) };
                call_site.add_attribute(AttributeLoc::Function, call_nounwind);
                inserted_site_count += 1;
                inserted_func_refs.insert(site.func_ref as usize);
            }

            let func_count = inserted_func_refs.len();
            pdebug!(
                tag,
                module,
                "已向 {} 个函数注入 {} 处 anti-disassembly 模板。",
                func_count,
                inserted_site_count
            );
            pinfo!(
                tag,
                module,
                "反反汇编注入完成：{} 个函数，{} 处模板。",
                func_count,
                inserted_site_count
            );
        }

        PreservedAnalyses::None
    }
}

#[cfg(test)]
mod tests {
    use super::{arch_from_triple, arch_reject_reason};

    #[test]
    fn arch_from_triple_maps_supported_arches() {
        assert_eq!(arch_from_triple("x86_64-unknown-linux-gnu"), Some("x86_64"));
        assert_eq!(arch_from_triple("i686-unknown-linux-gnu"), Some("x86"));
        assert_eq!(
            arch_from_triple("aarch64-unknown-linux-gnu"),
            Some("aarch64")
        );
        assert_eq!(arch_from_triple("arm64-apple-darwin"), Some("aarch64"));
        assert_eq!(arch_from_triple("x86_64h-apple-darwin"), Some("x86_64"));
        assert_eq!(arch_from_triple("riscv64-unknown-linux-gnu"), None);
        // 字节序 / PAC / ILP32 别名不能静默归一化。
        assert_eq!(arch_from_triple("aarch64_be-unknown-linux-gnu"), None);
        assert_eq!(arch_from_triple("arm64e-apple-darwin"), None);
        assert_eq!(arch_from_triple("arm64_32-apple-watchos"), None);
        assert_eq!(
            arch_reject_reason("aarch64_be-unknown-linux-gnu"),
            Some("大端 AArch64 的字节序与模板生成的汇编不一致")
        );
    }
}
