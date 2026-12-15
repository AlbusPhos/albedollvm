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

use std::collections::HashSet;

use lib_unknown::rand::core::random_range;
use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue};
use llvm_pass::llvm_sys::core::{
    LLVMGetInstructionOpcode, LLVMGetTailCallKind, LLVMGetTypeKind, LLVMTypeOf,
};
use llvm_pass::llvm_sys::{LLVMOpcode, LLVMTailCallKind, LLVMTypeKind};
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
}

fn arch_from_triple(triple: &str) -> Option<&'static str> {
    match triple.split('-').next().unwrap_or("") {
        "x86_64" => Some("x86_64"),
        "x86" | "i386" | "i486" | "i586" | "i686" => Some("x86"),
        _ => None,
    }
}

fn is_blocking_terminator(opcode: LLVMOpcode) -> bool {
    matches!(
        opcode,
        LLVMOpcode::LLVMInvoke
            | LLVMOpcode::LLVMCatchSwitch
            | LLVMOpcode::LLVMCleanupRet
            | LLVMOpcode::LLVMCatchRet
            | LLVMOpcode::LLVMResume
            | LLVMOpcode::LLVMIndirectBr
            | LLVMOpcode::LLVMCallBr
    )
}

/// 仅选择可安全插入模板调用的普通基本块。
fn block_is_safe_for_injection(bb: BasicBlock<'_>) -> bool {
    let Some(first) = bb.get_first_instruction() else {
        return false;
    };
    if unsafe { LLVMGetInstructionOpcode(first.as_value_ref()) } == LLVMOpcode::LLVMLandingPad {
        return false;
    }

    for inst in bb.get_instructions() {
        let raw = inst.as_value_ref();
        // SAFETY: inst 是当前基本块内的存活指令。
        if unsafe { LLVMGetTypeKind(LLVMTypeOf(raw)) } == LLVMTypeKind::LLVMTokenTypeKind {
            return false;
        }
        // SAFETY: 同上；musttail 调用与紧邻 ret 之间不可插入普通调用。
        if unsafe { LLVMGetInstructionOpcode(raw) } == LLVMOpcode::LLVMCall
            && unsafe { LLVMGetTailCallKind(raw) } == LLVMTailCallKind::LLVMTailCallKindMustTail
        {
            return false;
        }
    }

    let Some(terminator) = bb.get_terminator() else {
        return false;
    };
    !is_blocking_terminator(unsafe { LLVMGetInstructionOpcode(terminator.as_value_ref()) })
}

fn function_has_enum_attribute(func: FunctionValue<'_>, name: &str) -> bool {
    let kind = Attribute::get_named_enum_kind_id(name);
    func.get_enum_attribute(AttributeLoc::Function, kind)
        .is_some()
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
        {
            let inkwell_module = module.as_inkwell();
            let m = &*inkwell_module;
            for func in m.get_functions() {
                if func.as_global_value().is_declaration() || func.count_basic_blocks() == 0 {
                    continue;
                }
                if function_has_enum_attribute(func, "naked")
                    || function_has_enum_attribute(func, "returns_twice")
                {
                    continue;
                }
                let func_name = func.get_name().to_string_lossy().into_owned();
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

                let mut selected_blocks = Vec::new();
                for (block_index, bb) in func.get_basic_blocks().into_iter().enumerate() {
                    if selected_blocks.len() >= effective_cfg.max_sites_per_function {
                        break;
                    }
                    if !block_is_safe_for_injection(bb) {
                        continue;
                    }
                    if random_range(1..=100u8) > effective_cfg.block_pct {
                        continue;
                    }
                    selected_blocks.push(block_index);
                }

                for block_index in selected_blocks {
                    sites.push(PlannedSite {
                        func_name: func_name.clone(),
                        block_index,
                    });
                    marker_specs.push((effective_cfg.count, effective_cfg.garbage));
                }
            }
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

        let marker_set: HashSet<&str> = marker_names.iter().map(String::as_str).collect();
        module.for_each_function(|func| {
            if marker_set.contains(func.name()) {
                // 临时工程函数自带的 target-cpu / target-features 可能与宿主函数属性
                // 不一致，导致 AlwaysInliner 因目标属性不兼容而拒绝内联。
                func.with_inkwell(|f, _| {
                    f.remove_string_attribute(AttributeLoc::Function, "target-cpu");
                    f.remove_string_attribute(AttributeLoc::Function, "target-features");
                    f.remove_string_attribute(AttributeLoc::Function, "tune-cpu");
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
            for (site, marker_name) in sites.iter().zip(marker_names.iter()) {
                let func = m
                    .get_function(&site.func_name)
                    .unwrap_or_else(|| panic!("目标函数 {} 应仍存在于模块中", site.func_name));
                let blocks = func.get_basic_blocks();
                let block = *blocks
                    .get(site.block_index)
                    .unwrap_or_else(|| panic!("目标基本块索引 {} 越界", site.block_index));
                let terminator = block.get_terminator().expect("目标基本块应存在终结符");
                let marker = m
                    .get_function(marker_name)
                    .unwrap_or_else(|| panic!("模板函数 {marker_name} 应已链接进模块"));
                builder.position_before(&terminator);
                builder
                    .build_call(marker, &[], "")
                    .expect("应能在目标基本块中插入 anti-disassembly 模板调用");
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
