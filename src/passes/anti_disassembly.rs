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
use llvm_pass::inkwell::module::Module;
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue};
use llvm_pass::llvm_sys::core::{
    LLVMAliasGetAliasee, LLVMGetInstructionOpcode, LLVMGetNamedGlobalAlias, LLVMGetTailCallKind,
    LLVMGetTypeKind, LLVMIsAFunction, LLVMSetLinkage, LLVMTypeOf,
};
use llvm_pass::llvm_sys::{LLVMLinkage, LLVMOpcode, LLVMTailCallKind, LLVMTypeKind};
use llvm_pass::{ModulePass, ModuleRef, PreservedAnalyses};

use crate::utils::conf::CONFIG;
use crate::utils::conf::anti_disassembly::AntiDisassemblyConfig;
use crate::utils::conf::target_func::{FuncSymbol, PassRule, TargetDecision};
use crate::utils::ir_utils::{LinkOptions, anti_disassembly_markers_ir, link_ir_to_module};
use crate::{pdebug, perror, pinfo, pwarn};

pub const PASS_NAME: &str = "AntiDisassembly";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "anti_disassembly";

struct PlannedSite {
    func_name: String,
    block_index: usize,
    /// 入口块注入点：无条件插入到函数入口区域；其余为中间额外注入点。
    is_entry: bool,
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
    LandingPadFirst,
    TokenValue,
    MustTailInMiddle,
    UnsupportedTerminator(&'static str),
}

impl BlockRejectReason {
    fn label(self) -> &'static str {
        match self {
            Self::EmptyBlock => "入口/基本块为空",
            Self::MissingTerminator => "基本块缺少终结符",
            Self::LandingPadFirst => "首条指令为 landingpad",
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
    let Some(first) = bb.get_first_instruction() else {
        return Err(BlockRejectReason::EmptyBlock);
    };
    if unsafe { LLVMGetInstructionOpcode(first.as_value_ref()) } == LLVMOpcode::LLVMLandingPad {
        return Err(BlockRejectReason::LandingPadFirst);
    }

    for inst in bb.get_instructions() {
        let raw = inst.as_value_ref();
        // SAFETY: inst 是当前基本块内的存活指令。
        if unsafe { LLVMGetTypeKind(LLVMTypeOf(raw)) } == LLVMTypeKind::LLVMTokenTypeKind {
            return Err(BlockRejectReason::TokenValue);
        }
        // SAFETY: 同上；中间注入位于终结符之前，不能插到 musttail 与 ret 之间。
        if kind == InjectionSiteKind::Middle
            && unsafe { LLVMGetInstructionOpcode(raw) } == LLVMOpcode::LLVMCall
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
                    func_name: func_name.clone(),
                    block_index: 0,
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
                                func_name: func_name.clone(),
                                block_index,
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

        {
            let inkwell_module = module.as_inkwell();
            if let Err(err) =
                link_ir_to_module(&inkwell_module, marker_ir, LinkOptions::INTERNALIZE)
            {
                perror!(tag, module, "链接 anti-disassembly 模板失败: {}", err);
                return PreservedAnalyses::All;
            }
        }

        // 模板可能被 MergeFunctions 合并为 alias：解析出规范函数名用于设置属性，
        // 并把别名设为 internal（后续 GlobalDCE 会清理未使用的别名）。
        let resolved_marker_names: HashSet<String> = {
            let inkwell_module = module.as_inkwell();
            let m = &*inkwell_module;
            let mut names = HashSet::new();
            for marker_name in &marker_names {
                internalize_marker_alias(m, marker_name);
                if let Some(func) = resolve_marker_function(m, marker_name)
                    && let Ok(name) = func.get_name().to_str()
                {
                    names.insert(name.to_owned());
                }
            }
            names
        };
        let marker_nounwind = {
            let inkwell_module = module.as_inkwell();
            let m = &*inkwell_module;
            m.get_context()
                .create_enum_attribute(Attribute::get_named_enum_kind_id("nounwind"), 0)
        };
        module.for_each_function(|func| {
            if resolved_marker_names.contains(func.name()) {
                // 临时工程函数自带的 target-cpu / target-features 可能与宿主函数属性
                // 不一致，导致 AlwaysInliner 因目标属性不兼容而拒绝内联。
                func.with_inkwell(|f, _| {
                    f.remove_string_attribute(AttributeLoc::Function, "target-cpu");
                    f.remove_string_attribute(AttributeLoc::Function, "target-features");
                    f.remove_string_attribute(AttributeLoc::Function, "tune-cpu");
                    // 允许向以 invoke 终结的块注入的前提：模板函数保证不 unwind。
                    f.add_attribute(AttributeLoc::Function, marker_nounwind);
                });
                func.clear_noinline();
                func.set_alwaysinline();
                func.set_internal_linkage();
            }
        });

        {
            let inkwell_module = module.as_inkwell();
            let m = &*inkwell_module;
            let ctx = m.get_context();
            let builder = ctx.create_builder();
            let call_nounwind =
                ctx.create_enum_attribute(Attribute::get_named_enum_kind_id("nounwind"), 0);
            for (site, marker_name) in sites.iter().zip(marker_names.iter()) {
                let func = m
                    .get_function(&site.func_name)
                    .unwrap_or_else(|| panic!("目标函数 {} 应仍存在于模块中", site.func_name));
                let blocks = func.get_basic_blocks();
                let block = *blocks
                    .get(site.block_index)
                    .unwrap_or_else(|| panic!("目标基本块索引 {} 越界", site.block_index));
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
                    let insert_before = block
                        .get_instructions()
                        .find(|inst| {
                            let opcode = unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) };
                            !matches!(opcode, LLVMOpcode::LLVMPHI | LLVMOpcode::LLVMAlloca)
                        })
                        .unwrap_or_else(|| panic!("目标入口块应存在可插指令"));
                    builder.position_before(&insert_before);
                } else {
                    let terminator = block.get_terminator().expect("目标基本块应存在终结符");
                    builder.position_before(&terminator);
                }
                let call = builder
                    .build_call(marker, &[], "")
                    .expect("应能在目标基本块中插入 anti-disassembly 模板调用");
                call.add_attribute(AttributeLoc::Function, call_nounwind);
            }
        }

        let func_count = sites
            .iter()
            .map(|site| site.func_name.as_str())
            .collect::<HashSet<_>>()
            .len();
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
