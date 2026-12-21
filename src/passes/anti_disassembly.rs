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
//! 清理已无引用的模板函数。

use std::collections::{BTreeMap, HashSet};
use std::ffi::c_char;

use lib_unknown::rand::core::{random_range, shuffle};
use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::module::{Linkage, Module};
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue};
use llvm_pass::llvm_sys::core::{
    LLVMAliasGetAliasee, LLVMGetInstructionOpcode, LLVMGetNamedGlobalAlias, LLVMGetTailCallKind,
    LLVMGetTypeKind, LLVMIsAFunction, LLVMSetLinkage, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::LLVMValueRef;
use llvm_pass::llvm_sys::{LLVMLinkage, LLVMOpcode, LLVMTailCallKind, LLVMTypeKind};
use llvm_pass::{ModulePass, ModuleRef, PreservedAnalyses};

use crate::utils::conf::CONFIG;
use crate::utils::conf::anti_disassembly::AntiDisassemblyConfig;
use crate::utils::conf::target_func::{FuncSymbol, PassRule, TargetDecision};
use crate::utils::ir_utils::{
    LinkOptions, anti_disassembly_markers_ir, instruction_has_token, link_ir_to_module,
    rs2ir_effective_target,
};
use crate::{pdebug, perror, pinfo, pwarn};

pub const PASS_NAME: &str = "AntiDisassembly";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "anti_disassembly";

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
        "x86_64" => Some("x86_64"),
        "x86" | "i386" | "i486" | "i586" | "i686" => Some("x86"),
        // LLVM 在 Apple 平台使用 `arm64-*` 三元组别名表示 AArch64。
        "aarch64" | "arm64" => Some("aarch64"),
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
    HasLandingPad,
    TokenValue,
    MustTailInMiddle,
    UnsupportedTerminator(&'static str),
}

impl BlockRejectReason {
    fn label(self) -> &'static str {
        match self {
            Self::EmptyBlock => "入口/基本块为空",
            Self::MissingTerminator => "基本块缺少终结符",
            Self::HasLandingPad => "包含 landingpad",
            Self::TokenValue => "包含 token 型指令",
            Self::MustTailInMiddle => "中间块包含 musttail 调用",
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
/// `musttail` 仅允许入口注入（位于 musttail 调用之前），中间注入会插到
/// musttail 调用与紧邻 `ret` 之间，因此必须拒绝。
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
        if opcode == LLVMOpcode::LLVMLandingPad {
            return Err(BlockRejectReason::HasLandingPad);
        }
        if unsafe { LLVMGetTypeKind(LLVMTypeOf(raw)) } == LLVMTypeKind::LLVMTokenTypeKind
            || instruction_has_token(inst)
        {
            return Err(BlockRejectReason::TokenValue);
        }
        // SAFETY: 同上；中间注入位于终结符之前，不能插到 musttail 与 ret 之间。
        if kind == InjectionSiteKind::Middle
            && opcode == LLVMOpcode::LLVMCall
            && unsafe { LLVMGetTailCallKind(raw) } == LLVMTailCallKind::LLVMTailCallKindMustTail
        {
            return Err(BlockRejectReason::MustTailInMiddle);
        }
    }

    let Some(terminator) = bb.get_terminator() else {
        return Err(BlockRejectReason::MissingTerminator);
    };
    if let Some(name) =
        unsupported_terminator_name(unsafe { LLVMGetInstructionOpcode(terminator.as_value_ref()) })
    {
        return Err(BlockRejectReason::UnsupportedTerminator(name));
    }
    Ok(())
}

fn function_has_enum_attribute(func: FunctionValue<'_>, name: &str) -> bool {
    let kind = Attribute::get_named_enum_kind_id(name);
    func.get_enum_attribute(AttributeLoc::Function, kind)
        .is_some()
}

/// 将模板名解析为可调用的规范函数。
///
/// 模板不再用独立 link_section 区分后，两个完全相同的模板可能被 rustc 的
/// O3+LTO 管线经 LLVM MergeFunctions 合并为一个函数 + `GlobalAlias`；此时
/// 其中一个名字不再是 Function，需要跟随 alias 取回规范函数。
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
            pwarn!(
                tag,
                module,
                "目标架构 '{}' 不支持 anti-disassembly 注入，跳过。",
                triple_str
            );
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
                if let Err(reason) =
                    check_block_for_injection(entry_block, InjectionSiteKind::Entry)
                {
                    *entry_reject_counts.entry(reason.label()).or_default() += 1;
                    pwarn!(
                        tag,
                        module,
                        "函数 {} 的入口块不满足 anti-disassembly 注入安全条件，已跳过整函数（原因：{}）。",
                        func_name,
                        reason.label()
                    );
                    continue;
                }

                // 被选中的函数入口始终注入，不受 insert_count_max / insert_pct 影响。
                sites.push(PlannedSite {
                    func_ref: func.as_value_ref(),
                    block_index: 0,
                    func_name: func_name.clone(),
                    is_entry: true,
                });
                marker_specs.push((effective_cfg.asm_count, effective_cfg.asm_garbage));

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

        let (marker_ir, marker_names) = match anti_disassembly_markers_ir(arch, &marker_specs) {
            Ok(result) => result,
            Err(err) => {
                perror!(tag, module, "生成 anti-disassembly 模板失败: {}", err);
                return PreservedAnalyses::All;
            }
        };
        if !marker_ir.contains("asm sideeffect") {
            perror!(
                tag,
                module,
                "生成的 anti-disassembly 模板不含内联汇编（可能目标架构不匹配），跳过注入。"
            );
            return PreservedAnalyses::All;
        }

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
                // 临时工程函数自带的 target-cpu / target-features 可能与宿主函数属性
                // 不一致，导致 AlwaysInliner 因目标属性不兼容而拒绝内联。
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
            let builder = ctx.create_builder();
            let call_nounwind =
                ctx.create_enum_attribute(Attribute::get_named_enum_kind_id("nounwind"), 0);
            for (site, marker_name) in sites.iter().zip(marker_names.iter()) {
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
                let Some(marker) = resolve_marker_function(m, marker_name) else {
                    perror!(
                        tag,
                        module,
                        "模板函数 {} 未找到（可能已被合并或清理），跳过该注入点",
                        marker_name
                    );
                    continue;
                };
                if site.is_entry {
                    // 入口注入到入口块开头（跳过 PHI 与前导静态 alloca）。
                    let Some(insert_before) = block.get_instructions().find(|inst| {
                        let opcode = unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) };
                        !matches!(opcode, LLVMOpcode::LLVMPHI | LLVMOpcode::LLVMAlloca)
                    }) else {
                        perror!(
                            tag,
                            module,
                            "目标函数 {} 入口块没有可插入指令，跳过该注入点",
                            site.func_name
                        );
                        continue;
                    };
                    builder.position_before(&insert_before);
                } else {
                    let Some(terminator) = block.get_terminator() else {
                        perror!(
                            tag,
                            module,
                            "目标函数 {} 基本块缺少终结符，跳过该注入点",
                            site.func_name
                        );
                        continue;
                    };
                    builder.position_before(&terminator);
                }
                let Ok(call) = builder.build_call(marker, &[], "") else {
                    perror!(
                        tag,
                        module,
                        "在目标函数 {} 中插入 anti-disassembly 模板调用失败，跳过该注入点",
                        site.func_name
                    );
                    continue;
                };
                call.add_attribute(AttributeLoc::Function, call_nounwind);
            }
        }

        let mut seen_funcs: HashSet<usize> = HashSet::new();
        let func_count = sites
            .iter()
            .filter(|site| seen_funcs.insert(site.func_ref as usize))
            .count();
        pdebug!(
            tag,
            module,
            "已向 {} 个函数注入 {} 处 anti-disassembly 模板。",
            func_count,
            sites.len()
        );
        pinfo!(
            tag,
            module,
            "反反汇编注入完成：{} 个函数，{} 处模板。",
            func_count,
            sites.len()
        );
        PreservedAnalyses::None
    }
}

#[cfg(test)]
mod tests {
    use super::arch_from_triple;

    #[test]
    fn arch_from_triple_maps_supported_arches() {
        assert_eq!(arch_from_triple("x86_64-unknown-linux-gnu"), Some("x86_64"));
        assert_eq!(arch_from_triple("i686-unknown-linux-gnu"), Some("x86"));
        assert_eq!(
            arch_from_triple("aarch64-unknown-linux-gnu"),
            Some("aarch64")
        );
        assert_eq!(arch_from_triple("arm64-apple-darwin"), Some("aarch64"));
        assert_eq!(arch_from_triple("riscv64-unknown-linux-gnu"), None);
    }
}
