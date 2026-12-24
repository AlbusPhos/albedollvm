// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/entangle.rs

//! `control_flow_entanglement` 的受守卫边基础设施：不透明谓词桩链接、
//! 真实块假边支配关系校验、克隆垃圾块生成与幽灵状态维护。

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use lib_unknown::rand::core::{random, random_range};
use llvm_pass::InstructionExt;
use llvm_pass::inkwell::IntPredicate;
use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::builder::Builder;
use llvm_pass::inkwell::context::ContextRef;
use llvm_pass::inkwell::module::{Linkage, Module};
use llvm_pass::inkwell::types::{BasicType, IntType};
use llvm_pass::inkwell::values::{
    AsValueRef, BasicValue, BasicValueEnum, CallSiteValue, FunctionValue, GlobalValue,
    InstructionValue, IntValue, PointerValue,
};
use llvm_pass::llvm_sys::core::{
    LLVMAddIncoming, LLVMBuildPhi, LLVMCanValueUseFastMathFlags, LLVMConstInt, LLVMConstNull,
    LLVMConstReal, LLVMConstVector, LLVMCountIncoming, LLVMDeleteInstruction,
    LLVMDisposeValueMetadataEntries, LLVMGetAlignment, LLVMGetCallSiteEnumAttribute,
    LLVMGetElementType, LLVMGetEntryBasicBlock, LLVMGetEnumAttributeAtIndex,
    LLVMGetEnumAttributeKindForName, LLVMGetEnumAttributeValue, LLVMGetFunctionCallConv,
    LLVMGetIncomingBlock, LLVMGetIncomingValue, LLVMGetInstructionCallConv,
    LLVMGetInstructionOpcode, LLVMGetInstructionParent, LLVMGetIntTypeWidth,
    LLVMGetNumOperandBundles, LLVMGetNumOperands, LLVMGetOperand, LLVMGetSuccessor,
    LLVMGetTailCallKind, LLVMGetTypeKind, LLVMGetUndef, LLVMGetVectorSize,
    LLVMInstructionGetAllMetadataOtherThanDebugLoc, LLVMIsAInstruction, LLVMReplaceAllUsesWith,
    LLVMSetAlignment, LLVMSetFastMathFlags, LLVMSetMetadata, LLVMSetNNeg, LLVMSetOrdering,
    LLVMSetValueName2, LLVMSetVolatile, LLVMTypeOf, LLVMValueIsBasicBlock,
    LLVMValueMetadataEntriesGetKind,
};
use llvm_pass::llvm_sys::prelude::{LLVMBasicBlockRef, LLVMTypeRef, LLVMValueRef};
use llvm_pass::llvm_sys::{
    LLVMAtomicOrdering, LLVMAttributeIndex, LLVMFastMathNone, LLVMOpcode, LLVMTailCallKind,
    LLVMTypeKind,
};

use crate::utils::conf::control_flow_entanglement::{
    BOGUS_MAX_BLOCKS, BOGUS_MIN_BLOCKS, ControlFlowEntanglementConfig, FAKE_BACKEDGE_PCT,
    FAKE_MULTI_EXIT_PCT, PredLevel, SCATTER_LAYOUT,
};
use crate::utils::ir_utils::cfg::function_has_enum_attribute;
use crate::utils::ir_utils::{
    FuncletCache, LinkOptions, OpaquePredicatePolarity, OpaquePredicateTier, PREDICATES,
    link_ir_to_module, predicates_ir,
};

const SCRATCH_SIZE: u32 = 4096;
const SCRATCH_ALIGN: u32 = 64;
/// 单次真实块候选搜索最多模拟的候选边数。
const MAX_REAL_TARGET_TRIES: usize = 8;
/// 单函数真实块/假边 SSA 支配模拟的累计次数上限。
const MAX_EDGE_SIMULATIONS_PER_FUNC: usize = 4096;
/// 函数原始真实块数（排除 CFE 自生成假块）超过该值时禁用真实块/假回边模拟，直接回退到克隆垃圾块。
const MAX_SIMULATED_BLOCKS: usize = 512;
/// CFE 生成的假块名前缀；再次运行 CFE 时据此跳过自生成块。
pub(crate) const BOGUS_BLOCK_PREFIX: &str = "__llvm_cfe_blk";

/// 判断基本块是否为 CFE 生成的前缀假块（克隆垃圾块、守卫 / `switch` trampoline 或 twin 块）。
pub(crate) fn is_generated_bogus_block(bb: BasicBlock<'_>) -> bool {
    bb.get_name()
        .to_string_lossy()
        .starts_with(BOGUS_BLOCK_PREFIX)
}

/// 链接并查找全部不透明谓词桩；失败时返回错误字符串。
pub(crate) fn link_predicates<'ctx>(
    module: &Module<'ctx>,
) -> Result<Vec<FunctionValue<'ctx>>, String> {
    let ir_text = predicates_ir()?;
    link_ir_to_module(module, ir_text, LinkOptions::INTERNALIZE).map_err(|e| e.to_string())?;
    let mut fns = Vec::with_capacity(PREDICATES.len());
    for (idx, spec) in PREDICATES.iter().enumerate() {
        let Some(f) = module.get_function(spec.name) else {
            return Err(format!("谓词桩符号 {} 未在链接后的模块中找到", spec.name));
        };
        // 链接后立即重命名为无共享语义的随机内部符号，避免符号表暴露谓词类型。
        let random_name = format!("q{:x}_{idx}", random::<u64>());
        // SAFETY: f 是存活函数值；名称字节仅在调用期间借用。
        unsafe {
            LLVMSetValueName2(
                f.as_value_ref(),
                random_name.as_ptr().cast(),
                random_name.len(),
            );
        }
        fns.push(f);
    }
    Ok(fns)
}

/// 垃圾块克隆池的 opcode 白名单。
///
/// 守卫边把垃圾块放在恒假侧之后，垃圾块只在静态上参与 CFG 而不会在运行期执行，
/// 因此除纯运算外也允许克隆内存/原子/调用等副作用指令以提升逼真度。
fn is_cloneable_opcode(opcode: LLVMOpcode) -> bool {
    matches!(
        opcode,
        LLVMOpcode::LLVMAdd
            | LLVMOpcode::LLVMFAdd
            | LLVMOpcode::LLVMSub
            | LLVMOpcode::LLVMFSub
            | LLVMOpcode::LLVMMul
            | LLVMOpcode::LLVMFMul
            | LLVMOpcode::LLVMUDiv
            | LLVMOpcode::LLVMSDiv
            | LLVMOpcode::LLVMFDiv
            | LLVMOpcode::LLVMURem
            | LLVMOpcode::LLVMSRem
            | LLVMOpcode::LLVMFRem
            | LLVMOpcode::LLVMShl
            | LLVMOpcode::LLVMLShr
            | LLVMOpcode::LLVMAShr
            | LLVMOpcode::LLVMAnd
            | LLVMOpcode::LLVMOr
            | LLVMOpcode::LLVMXor
            | LLVMOpcode::LLVMICmp
            | LLVMOpcode::LLVMFCmp
            | LLVMOpcode::LLVMTrunc
            | LLVMOpcode::LLVMZExt
            | LLVMOpcode::LLVMSExt
            | LLVMOpcode::LLVMFPToUI
            | LLVMOpcode::LLVMFPToSI
            | LLVMOpcode::LLVMUIToFP
            | LLVMOpcode::LLVMSIToFP
            | LLVMOpcode::LLVMFPTrunc
            | LLVMOpcode::LLVMFPExt
            | LLVMOpcode::LLVMPtrToInt
            | LLVMOpcode::LLVMBitCast
            | LLVMOpcode::LLVMLoad
            | LLVMOpcode::LLVMStore
            | LLVMOpcode::LLVMAtomicCmpXchg
            | LLVMOpcode::LLVMAtomicRMW
            | LLVMOpcode::LLVMFence
            | LLVMOpcode::LLVMCall
    )
}

/// 克隆 call 时必须拒绝的参数 ABI 属性：这些属性要求实参满足特殊约束
/// （如 inalloca/swifterror 必须来自特定 alloca），替换为 scratch 缓冲区会产出非法 IR。
const UNSAFE_CLONE_PARAM_ATTRS: &[&str] = &[
    "inalloca",
    "swifterror",
    "preallocated",
    "sret",
    "byval",
    "byref",
    "nest",
    "returned",
    "inreg",
    "swiftself",
    "swiftasync",
];

fn call_has_unsafe_clone_attrs(call: CallSiteValue<'_>, callee: FunctionValue<'_>) -> bool {
    let raw_call = call.as_value_ref();
    let raw_callee = callee.as_value_ref();
    let param_count = callee.get_type().count_param_types();
    // SAFETY: attr 名称在调用期间有效；kind 查询不修改 LLVM 状态。
    let align_kind = unsafe { LLVMGetEnumAttributeKindForName(b"align".as_ptr() as *const _, 5) };
    for name in UNSAFE_CLONE_PARAM_ATTRS {
        // SAFETY: name 字节切片在调用期间有效；只读查询属性 kind，不修改 LLVM 状态。
        let kind =
            unsafe { LLVMGetEnumAttributeKindForName(name.as_ptr() as *const _, name.len()) };
        if kind == 0 {
            continue;
        }
        for idx in 1..=param_count {
            let attr_idx = idx as LLVMAttributeIndex;
            // SAFETY: call/callee 是当前模块存活值；attr_idx 在参数属性索引范围内。
            unsafe {
                if !LLVMGetCallSiteEnumAttribute(raw_call, attr_idx, kind).is_null()
                    || !LLVMGetEnumAttributeAtIndex(raw_callee, attr_idx, kind).is_null()
                {
                    return true;
                }
            }
        }
    }
    if align_kind != 0 {
        for idx in 1..=param_count {
            let attr_idx = idx as LLVMAttributeIndex;
            // SAFETY: call/callee 是同上下文存活值且 attr_idx 在参数属性索引范围内；
            // 只读查询 align 属性值，超出 scratch 对齐的 align 会被 scratch 实参违反。
            unsafe {
                let callsite_attr = LLVMGetCallSiteEnumAttribute(raw_call, attr_idx, align_kind);
                let callee_attr = LLVMGetEnumAttributeAtIndex(raw_callee, attr_idx, align_kind);
                if (!callsite_attr.is_null()
                    && LLVMGetEnumAttributeValue(callsite_attr) > u64::from(SCRATCH_ALIGN))
                    || (!callee_attr.is_null()
                        && LLVMGetEnumAttributeValue(callee_attr) > u64::from(SCRATCH_ALIGN))
                {
                    return true;
                }
            }
        }
    }
    ["noreturn", "returns_twice", "naked"].iter().any(|name| {
        let kind = Attribute::get_named_enum_kind_id(name);
        kind != 0
            && call
                .get_enum_attribute(AttributeLoc::Function, kind)
                .is_some()
    })
}

/// 判断调用是否可安全克隆到垃圾块：仅直接调用、非 intrinsic、无 operand bundle、
/// 非内联汇编，要求 C 调用约定且被调函数非变参、不含 ABI 敏感参数属性，并跳过
/// 调用点或被调函数带 `naked` / `returns_twice` / `noreturn` 属性的调用。
fn is_cloneable_call(inst: InstructionValue<'_>) -> bool {
    // SAFETY: inst 是存活调用指令。
    if unsafe { LLVMGetNumOperandBundles(inst.as_value_ref()) } != 0 {
        return false;
    }
    if inst.is_inline_asm_call() {
        return false;
    }
    let Ok(call) = CallSiteValue::try_from(inst) else {
        return false;
    };
    let Some(callee) = call.get_called_fn_value() else {
        return false;
    };
    let name = callee.get_name().to_string_lossy();
    if name.starts_with("llvm.") {
        return false;
    }
    if function_has_enum_attribute(callee, "naked")
        || function_has_enum_attribute(callee, "returns_twice")
        || function_has_enum_attribute(callee, "noreturn")
    {
        return false;
    }
    if callee.get_type().is_var_arg() {
        return false;
    }
    // SAFETY: inst/callee 均为同一上下文中的存活值；只读查询调用约定。
    let inst_conv = unsafe { LLVMGetInstructionCallConv(inst.as_value_ref()) };
    // SAFETY: callee 是存活函数值；只读查询函数调用约定。
    let callee_conv = unsafe { LLVMGetFunctionCallConv(callee.as_value_ref()) };
    if inst_conv != 0 || callee_conv != 0 {
        return false;
    }
    if call_has_unsafe_clone_attrs(call, callee) {
        return false;
    }
    true
}

fn is_cloneable_instruction(inst: InstructionValue<'_>) -> bool {
    if inst.is_terminator() || inst.has_token() {
        return false;
    }
    let raw = inst.as_value_ref();
    // SAFETY: inst 是存活指令。
    let opcode = unsafe { LLVMGetInstructionOpcode(raw) };
    if !is_cloneable_opcode(opcode) {
        return false;
    }
    match opcode {
        LLVMOpcode::LLVMCall => is_cloneable_call(inst),
        LLVMOpcode::LLVMLoad
        | LLVMOpcode::LLVMStore
        | LLVMOpcode::LLVMAtomicRMW
        | LLVMOpcode::LLVMAtomicCmpXchg => {
            // SAFETY: inst 是存活内存访问指令；scratch 对齐需覆盖原指令对齐。
            unsafe { LLVMGetAlignment(raw) <= SCRATCH_ALIGN }
        }
        _ => true,
    }
}

/// 收集可克隆指令池；含 token 指令（典型为 WinEH funclet）的函数跳过调用克隆，
/// 避免把普通调用注入需要 funclet bundle 的区域。
pub(crate) fn build_clone_pool(func: FunctionValue) -> Vec<InstructionValue> {
    let allow_calls = !func
        .get_basic_blocks()
        .iter()
        .any(|bb| bb.get_instructions().any(|inst| inst.has_token()));
    let mut pool = Vec::new();
    for bb in func.get_basic_blocks() {
        for inst in bb.get_instructions() {
            if !is_cloneable_instruction(inst) {
                continue;
            }
            // SAFETY: inst 是存活指令。
            let opcode = unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) };
            if opcode == LLVMOpcode::LLVMCall && !allow_calls {
                continue;
            }
            pool.push(inst);
        }
    }
    pool
}

fn is_pure_cloneable_opcode(opcode: LLVMOpcode) -> bool {
    matches!(
        opcode,
        LLVMOpcode::LLVMAdd
            | LLVMOpcode::LLVMFAdd
            | LLVMOpcode::LLVMSub
            | LLVMOpcode::LLVMFSub
            | LLVMOpcode::LLVMMul
            | LLVMOpcode::LLVMFMul
            | LLVMOpcode::LLVMUDiv
            | LLVMOpcode::LLVMSDiv
            | LLVMOpcode::LLVMFDiv
            | LLVMOpcode::LLVMURem
            | LLVMOpcode::LLVMSRem
            | LLVMOpcode::LLVMFRem
            | LLVMOpcode::LLVMShl
            | LLVMOpcode::LLVMLShr
            | LLVMOpcode::LLVMAShr
            | LLVMOpcode::LLVMAnd
            | LLVMOpcode::LLVMOr
            | LLVMOpcode::LLVMXor
            | LLVMOpcode::LLVMICmp
            | LLVMOpcode::LLVMFCmp
            | LLVMOpcode::LLVMTrunc
            | LLVMOpcode::LLVMZExt
            | LLVMOpcode::LLVMSExt
            | LLVMOpcode::LLVMFPToUI
            | LLVMOpcode::LLVMFPToSI
            | LLVMOpcode::LLVMUIToFP
            | LLVMOpcode::LLVMSIToFP
            | LLVMOpcode::LLVMFPTrunc
            | LLVMOpcode::LLVMFPExt
            | LLVMOpcode::LLVMPtrToInt
            | LLVMOpcode::LLVMBitCast
    )
}

/// 收集可在语义双胞胎路径中执行的纯计算指令池（不含内存/调用/原子等副作用）。
pub(crate) fn build_twin_pool(func: FunctionValue) -> Vec<InstructionValue> {
    let mut pool = Vec::new();
    for bb in func.get_basic_blocks() {
        for inst in bb.get_instructions() {
            if inst.is_terminator() || inst.has_token() {
                continue;
            }
            let raw = inst.as_value_ref();
            // SAFETY: inst 是存活指令。
            let opcode = unsafe { LLVMGetInstructionOpcode(raw) };
            if is_pure_cloneable_opcode(opcode) {
                pool.push(inst);
            }
        }
    }
    pool
}

/// 当前函数可达基本块的支配关系快照（用于筛选 IR 合法的真实块假边目标）。
struct DomSummary<'ctx> {
    blocks: Vec<BasicBlock<'ctx>>,
    index_by_ptr: BTreeMap<usize, usize>,
    reachable: Vec<bool>,
    preds: Vec<Vec<usize>>,
    doms: Vec<Vec<u64>>,
    reachable_mask: Vec<u64>,
    words: usize,
    entry_idx: usize,
}

impl<'ctx> DomSummary<'ctx> {
    fn compute(func: FunctionValue<'ctx>) -> Option<Self> {
        let blocks = func.get_basic_blocks();
        if blocks.is_empty() {
            return None;
        }
        let n = blocks.len();
        let index_by_ptr: BTreeMap<usize, usize> = blocks
            .iter()
            .enumerate()
            .map(|(idx, bb)| (bb.as_mut_ptr() as usize, idx))
            .collect();
        // SAFETY: func 是当前模块中的存活函数，入口块查询只读 CFG。
        let entry_ptr = unsafe { LLVMGetEntryBasicBlock(func.as_value_ref()) };
        let entry_idx = *index_by_ptr.get(&(entry_ptr as usize))?;
        let mut succs = vec![Vec::new(); n];
        for (idx, bb) in blocks.iter().enumerate() {
            let Some(term) = bb.get_terminator() else {
                continue;
            };
            for k in 0..term.num_successors() {
                let Some(succ) = term.get_successor(k) else {
                    continue;
                };
                let Some(&to) = index_by_ptr.get(&(succ.as_mut_ptr() as usize)) else {
                    continue;
                };
                if !succs[idx].contains(&to) {
                    succs[idx].push(to);
                }
            }
        }
        let mut reachable = vec![false; n];
        let mut stack = vec![entry_idx];
        while let Some(idx) = stack.pop() {
            if reachable[idx] {
                continue;
            }
            reachable[idx] = true;
            for &to in &succs[idx] {
                if !reachable[to] {
                    stack.push(to);
                }
            }
        }
        let mut preds = vec![Vec::new(); n];
        for idx in 0..n {
            if !reachable[idx] {
                continue;
            }
            for &to in &succs[idx] {
                if reachable[to] {
                    preds[to].push(idx);
                }
            }
        }
        let words = n.div_ceil(64);
        let mut reachable_mask = vec![0u64; words];
        for (idx, &is_reachable) in reachable.iter().enumerate() {
            if is_reachable {
                reachable_mask[idx / 64] |= 1u64 << (idx % 64);
            }
        }
        let mut doms = vec![vec![0u64; words]; n];
        for (idx, dom) in doms.iter_mut().enumerate() {
            if !reachable[idx] {
                continue;
            }
            if idx == entry_idx {
                dom[idx / 64] |= 1u64 << (idx % 64);
            } else {
                *dom = reachable_mask.clone();
            }
        }
        loop {
            let mut changed = false;
            for idx in 0..n {
                if !reachable[idx] || idx == entry_idx {
                    continue;
                }
                let mut next = reachable_mask.clone();
                for &pred in &preds[idx] {
                    if !reachable[pred] {
                        continue;
                    }
                    for (dst, src) in next.iter_mut().zip(&doms[pred]) {
                        *dst &= *src;
                    }
                }
                next[idx / 64] |= 1u64 << (idx % 64);
                if next != doms[idx] {
                    doms[idx] = next;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        Some(Self {
            blocks,
            index_by_ptr,
            reachable,
            preds,
            doms,
            reachable_mask,
            words,
            entry_idx,
        })
    }

    fn is_reachable(&self, idx: usize) -> bool {
        self.reachable.get(idx).copied().unwrap_or(false)
    }

    /// 在现有 CFG 上模拟新增 `from -> to` 边后的支配集合。
    fn simulated_doms(&self, from: usize, to: usize) -> Vec<Vec<u64>> {
        let n = self.blocks.len();
        let mut doms = vec![vec![0u64; self.words]; n];
        for (idx, dom) in doms.iter_mut().enumerate() {
            if !self.reachable[idx] {
                continue;
            }
            if idx == self.entry_idx {
                dom[idx / 64] |= 1u64 << (idx % 64);
            } else {
                *dom = self.reachable_mask.clone();
            }
        }
        loop {
            let mut changed = false;
            for idx in 0..n {
                if !self.reachable[idx] || idx == self.entry_idx {
                    continue;
                }
                let mut next = self.reachable_mask.clone();
                for &pred in &self.preds[idx] {
                    if !self.reachable[pred] {
                        continue;
                    }
                    for (dst, src) in next.iter_mut().zip(&doms[pred]) {
                        *dst &= *src;
                    }
                }
                if idx == to && self.reachable[from] {
                    for (dst, src) in next.iter_mut().zip(&doms[from]) {
                        *dst &= *src;
                    }
                }
                next[idx / 64] |= 1u64 << (idx % 64);
                if next != doms[idx] {
                    doms[idx] = next;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        doms
    }
}

fn mask_contains(mask: &[u64], idx: usize) -> bool {
    (mask[idx / 64] >> (idx % 64)) & 1 != 0
}

fn instruction_parent_idx(value: LLVMValueRef, dom: &DomSummary<'_>) -> Option<usize> {
    // SAFETY: 先区分基本块值再查询指令父基本块，避免对基本块指针做指令类型转换。
    unsafe {
        if LLVMValueIsBasicBlock(value) != 0 || LLVMIsAInstruction(value).is_null() {
            return None;
        }
        let parent = LLVMGetInstructionParent(value);
        if parent.is_null() {
            return None;
        }
        dom.index_by_ptr.get(&(parent as usize)).copied()
    }
}

/// 若 `value` 是 `invoke` 指令，返回其正常后继块在快照中的下标。
fn invoke_normal_dest_idx(value: LLVMValueRef, dom: &DomSummary<'_>) -> Option<usize> {
    // SAFETY: value 已被 instruction_parent_idx 确认为指令值。
    if unsafe { LLVMGetInstructionOpcode(value) } != LLVMOpcode::LLVMInvoke {
        return None;
    }
    // SAFETY: invoke 的后继 0 为正常目标。
    let normal = unsafe { LLVMGetSuccessor(value, 0) };
    if normal.is_null() {
        return None;
    }
    dom.index_by_ptr.get(&(normal as usize)).copied()
}

/// 按 LLVM DominatorTree 规则判断新增边后的 CFG 中，
/// `invoke` 结果所在的正常边是否支配使用点所在块。
fn invoke_edge_dominates_block(
    dom: &DomSummary<'_>,
    new_doms: &[Vec<u64>],
    new_from: usize,
    new_to: usize,
    def_idx: usize,
    normal_idx: usize,
    use_idx: usize,
) -> bool {
    // LLVM DominatorTree 语义：正常目标必须先支配使用点所在块。
    if !mask_contains(&new_doms[use_idx], normal_idx) {
        return false;
    }
    let mut preds = dom.preds[normal_idx].clone();
    if new_to == normal_idx && !preds.contains(&new_from) {
        preds.push(new_from);
    }
    // 正常目标只有一个前驱时，invoke 正常边必然支配该目标及其支配的所有块。
    if preds.len() == 1 && preds[0] == def_idx {
        return true;
    }
    // 多前驱时，仅当正常目标支配其余所有前驱块，正常边才仍支配正常目标。
    preds
        .iter()
        .all(|&pred| pred == def_idx || mask_contains(&new_doms[pred], normal_idx))
}

/// 精确校验模拟新增 `from -> target` 边后的 SSA 支配关系仍成立。
///
/// 扫描可达块中的普通操作数与 PHI incoming 定义块；任何定义块在新 CFG 下不再
/// 支配使用点/前驱块时返回 false。`invoke` 结果只在正常边上可用，需按
/// 正常边的边支配关系检查，不能简单按 `invoke` 所在块支配性判断。
fn ssa_dominance_valid_with_new_edge(
    dom: &DomSummary<'_>,
    new_doms: &[Vec<u64>],
    new_from: usize,
    new_to: usize,
) -> bool {
    for (block_idx, &bb) in dom.blocks.iter().enumerate() {
        // CFE 自生成的假块指令只在假边内部使用，跳过以降低扫描开销。
        if !dom.is_reachable(block_idx) || is_generated_bogus_block(bb) {
            continue;
        }
        for inst in bb.get_instructions() {
            let raw = inst.as_value_ref();
            // SAFETY: inst 是存活指令。
            let opcode = unsafe { LLVMGetInstructionOpcode(raw) };
            if opcode == LLVMOpcode::LLVMPHI {
                // SAFETY: PHI 指令的 incoming 查询接口要求有效 PHI 值。
                let count = unsafe { LLVMCountIncoming(raw) };
                for incoming_idx in 0..count {
                    // SAFETY: incoming_idx 在 PHI incoming 数量范围内。
                    let value = unsafe { LLVMGetIncomingValue(raw, incoming_idx) };
                    // SAFETY: 同一存活 PHI 与合法索引；只读取得对应 incoming 前驱块。
                    let pred_bb = unsafe { LLVMGetIncomingBlock(raw, incoming_idx) };
                    if value.is_null() || pred_bb.is_null() {
                        continue;
                    }
                    let Some(&pred_idx) = dom.index_by_ptr.get(&(pred_bb as usize)) else {
                        continue;
                    };
                    if !dom.is_reachable(pred_idx) {
                        continue;
                    }
                    let Some(def_idx) = instruction_parent_idx(value, dom) else {
                        continue;
                    };
                    if let Some(normal_idx) = invoke_normal_dest_idx(value, dom) {
                        // PHI 使用发生在 incoming 前驱边末端；直接来自 invoke 正常边时合法。
                        if block_idx == normal_idx && pred_idx == def_idx {
                            continue;
                        }
                        if !invoke_edge_dominates_block(
                            dom, new_doms, new_from, new_to, def_idx, normal_idx, pred_idx,
                        ) {
                            return false;
                        }
                    } else if def_idx != pred_idx && !mask_contains(&new_doms[pred_idx], def_idx) {
                        return false;
                    }
                }
                continue;
            }
            // SAFETY: raw 是存活指令。
            let num_ops = unsafe { LLVMGetNumOperands(raw) } as u32;
            for op_idx in 0..num_ops {
                // SAFETY: op_idx 在指令操作数范围内。
                let value = unsafe { LLVMGetOperand(raw, op_idx) };
                if value.is_null() {
                    continue;
                }
                let Some(def_idx) = instruction_parent_idx(value, dom) else {
                    continue;
                };
                if let Some(normal_idx) = invoke_normal_dest_idx(value, dom) {
                    if !invoke_edge_dominates_block(
                        dom, new_doms, new_from, new_to, def_idx, normal_idx, block_idx,
                    ) {
                        return false;
                    }
                } else if def_idx != block_idx && !mask_contains(&new_doms[block_idx], def_idx) {
                    return false;
                }
            }
        }
    }
    true
}

/// 真实块候选不能是 EH pad / funclet，且终结符不是 `unreachable`。
/// 允许含 PHI：新增假前驱边时会为 PHI 补 incoming。
fn real_target_block_eligible(bb: BasicBlock<'_>) -> bool {
    if is_generated_bogus_block(bb)
        || crate::utils::ir_utils::cfg::is_landing_pad_block(bb)
        || crate::utils::ir_utils::cfg::block_has_token(bb)
    {
        return false;
    }
    match bb.get_terminator() {
        // SAFETY: term 是存活终结指令。
        Some(term) => {
            (unsafe { LLVMGetInstructionOpcode(term.as_value_ref()) })
                != LLVMOpcode::LLVMUnreachable
        }
        None => false,
    }
}

/// 在 `dom` 快照上校验新增 `from -> to` 边是否仍满足 SSA 支配关系。
fn valid_new_edge(dom: &DomSummary<'_>, from_idx: usize, to_idx: usize) -> bool {
    if !dom.is_reachable(from_idx) || !dom.is_reachable(to_idx) {
        return false;
    }
    let new_doms = dom.simulated_doms(from_idx, to_idx);
    ssa_dominance_valid_with_new_edge(dom, &new_doms, from_idx, to_idx)
}

fn reserve_edge_simulation(simulations: &Cell<usize>) -> bool {
    let used = simulations.get();
    if used >= MAX_EDGE_SIMULATIONS_PER_FUNC {
        return false;
    }
    simulations.set(used + 1);
    true
}

/// 支配关系快照缓存。块数不足以为键：不改变块数的边必须显式失效。
pub(crate) struct DomSnapshot<'ctx> {
    block_count: usize,
    dom: DomSummary<'ctx>,
}

impl<'a, 'ctx> GuardContext<'a, 'ctx> {
    /// 在函数当前 CFG 的支配关系快照上执行 `f`。
    fn with_dom_summary<R>(
        &self,
        func: FunctionValue<'ctx>,
        f: impl FnOnce(&DomSummary<'ctx>) -> R,
    ) -> Option<R> {
        let block_count = func.count_basic_blocks() as usize;
        {
            let cache = self.dom_cache.borrow();
            if let Some(snapshot) = cache.as_ref()
                && snapshot.block_count == block_count
            {
                return Some(f(&snapshot.dom));
            }
        }
        let dom = DomSummary::compute(func)?;
        *self.dom_cache.borrow_mut() = Some(DomSnapshot { block_count, dom });
        let cache = self.dom_cache.borrow();
        cache.as_ref().map(|snapshot| f(&snapshot.dom))
    }

    /// 后继边变化后调用。块数不变时不能靠缓存键自动失效。
    fn invalidate_dom_cache(&self) {
        *self.dom_cache.borrow_mut() = None;
    }

    /// 两个块是否属于同一 funclet 区域（都无 funclet 或共享同一 pad）。
    fn same_funclet(
        &self,
        func: FunctionValue<'ctx>,
        a: BasicBlock<'ctx>,
        b: BasicBlock<'ctx>,
    ) -> bool {
        let mut cache = self.funclet_cache.borrow_mut();
        // SAFETY: func/a/b 属于当前存活模块与上下文，查询只读 CFG。
        unsafe {
            let pad_a = cache.funclet_pad(func.as_value_ref(), a.as_mut_ptr());
            let pad_b = cache.funclet_pad(func.as_value_ref(), b.as_mut_ptr());
            pad_a == pad_b
        }
    }
}

/// 随机选择一个原始真实基本块作为假边目标。
///
/// 先按当前 CFG 粗筛候选，再模拟新增 `from -> target` 边精确校验 SSA
/// 支配关系；失败重试后返回 `None`。单次搜索最多尝试少量候选，大函数或
/// 预算耗尽时直接返回 `None` 回退到垃圾块，避免反复模拟全 CFG。
/// 目标已支配来源（回边）或边已存在时不模拟、不消耗尝试次数与模拟预算。
fn choose_safe_real_target<'ctx>(
    g: &GuardContext<'_, 'ctx>,
    func: FunctionValue<'ctx>,
    from: BasicBlock<'ctx>,
    excluded: &[BasicBlock<'ctx>],
) -> Option<BasicBlock<'ctx>> {
    if g.real_targets.len() > MAX_SIMULATED_BLOCKS {
        g.block_gate_skips.set(g.block_gate_skips.get() + 1);
        return None;
    }
    g.with_dom_summary(func, |dom| {
        let from_ptr = from.as_mut_ptr() as usize;
        let from_idx = *dom.index_by_ptr.get(&from_ptr)?;
        if !dom.is_reachable(from_idx) {
            return None;
        }
        let mut candidates: Vec<(usize, BasicBlock<'ctx>, usize)> = Vec::new();
        for &bb in g.real_targets {
            let ptr = bb.as_mut_ptr() as usize;
            let Some(&idx) = dom.index_by_ptr.get(&ptr) else {
                continue;
            };
            if idx == dom.entry_idx
                || ptr == from_ptr
                || !dom.is_reachable(idx)
                || excluded
                    .iter()
                    .any(|excluded| excluded.as_mut_ptr() == bb.as_mut_ptr())
                || !real_target_block_eligible(bb)
                || !g.same_funclet(func, from, bb)
            {
                continue;
            }
            // 优先指向结构上更有价值的块：循环头、多前驱汇合块、含 PHI 的块。
            let mut weight = 1usize;
            let has_phi = bb.get_instructions().any(|inst| {
                // SAFETY: inst 是存活指令。
                (unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) }) == LLVMOpcode::LLVMPHI
            });
            if has_phi {
                weight += 2;
            }
            if dom.preds[idx].len() > 1 {
                weight += 1;
            }
            if dom.preds[idx]
                .iter()
                .any(|&pred| dom.is_reachable(pred) && mask_contains(&dom.doms[pred], idx))
            {
                weight += 3;
            }
            candidates.push((idx, bb, weight));
        }
        let cheap: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter_map(|(i, (idx, _, _))| {
                (mask_contains(&dom.doms[from_idx], *idx) || dom.preds[*idx].contains(&from_idx))
                    .then_some(i)
            })
            .collect();
        if !cheap.is_empty() {
            let pick = cheap[random_range(0..cheap.len())];
            g.real_edge_hits.set(g.real_edge_hits.get() + 1);
            return Some(candidates[pick].1);
        }
        let max_tries = candidates.len().min(MAX_REAL_TARGET_TRIES);
        for _ in 0..max_tries {
            if !reserve_edge_simulation(&g.simulations_used) {
                g.budget_exhausted.set(true);
                break;
            }
            let total: usize = candidates.iter().map(|(_, _, weight)| *weight).sum();
            let mut roll = random_range(0..total);
            let mut pick = 0usize;
            for (i, (_, _, weight)) in candidates.iter().enumerate() {
                if roll < *weight {
                    pick = i;
                    break;
                }
                roll -= *weight;
            }
            let (idx, bb, _) = candidates.swap_remove(pick);
            if valid_new_edge(dom, from_idx, idx) {
                g.real_edge_hits.set(g.real_edge_hits.get() + 1);
                return Some(bb);
            }
        }
        None
    })
    .flatten()
}

fn choose_real_target<'ctx>(
    g: &GuardContext<'_, 'ctx>,
    func: FunctionValue<'ctx>,
    prev: BasicBlock<'ctx>,
    real_next: BasicBlock<'ctx>,
) -> Option<BasicBlock<'ctx>> {
    choose_safe_real_target(g, func, prev, &[real_next])
}

/// 判断新增 `from -> to` 边是否合法（用于假回边等任意目标）。
fn can_add_edge<'ctx>(
    g: &GuardContext<'_, 'ctx>,
    func: FunctionValue<'ctx>,
    from: BasicBlock<'ctx>,
    to: BasicBlock<'ctx>,
) -> bool {
    if from.as_mut_ptr() == to.as_mut_ptr() {
        return true;
    }
    if g.real_targets.len() > MAX_SIMULATED_BLOCKS {
        g.block_gate_skips.set(g.block_gate_skips.get() + 1);
        return false;
    }
    if !g.same_funclet(func, from, to) {
        return false;
    }
    g.with_dom_summary(func, |dom| {
        let Some(&from_idx) = dom.index_by_ptr.get(&(from.as_mut_ptr() as usize)) else {
            return false;
        };
        let Some(&to_idx) = dom.index_by_ptr.get(&(to.as_mut_ptr() as usize)) else {
            return false;
        };
        if !dom.is_reachable(from_idx) || !dom.is_reachable(to_idx) || to_idx == dom.entry_idx {
            return false;
        }
        // 便宜接受：目标已支配来源（回边）或边已存在时不模拟。
        if mask_contains(&dom.doms[from_idx], to_idx) || dom.preds[to_idx].contains(&from_idx) {
            return true;
        }
        if !reserve_edge_simulation(&g.simulations_used) {
            g.budget_exhausted.set(true);
            return false;
        }
        valid_new_edge(dom, from_idx, to_idx)
    })
    .unwrap_or(false)
}

/// 创建垃圾块克隆使用的模块级内部可见的 scratch 缓冲区。
pub(crate) fn create_scratch_global<'ctx>(
    module: &Module<'ctx>,
    ctx: ContextRef<'ctx>,
    name: &str,
) -> PointerValue<'ctx> {
    let arr_ty = ctx.i8_type().array_type(SCRATCH_SIZE);
    let global = module.add_global(arr_ty, None, name);
    global.set_linkage(Linkage::Internal);
    global.set_alignment(SCRATCH_ALIGN);
    global.set_initializer(&arr_ty.const_zero());
    global.as_pointer_value()
}

/// 克隆池中是否存在指针类型操作数（用于按需创建 scratch 全局量）。
///
/// 调用指令的被调操作数恒为函数指针且克隆时原样保留，不替换为 scratch，
/// 因此跳过该操作数，避免只有纯整数调用时误创建 scratch 全局量。
pub(crate) fn pool_needs_scratch(pool: &[InstructionValue<'_>]) -> bool {
    pool.iter().any(|inst| {
        let raw = inst.as_value_ref();
        // SAFETY: inst 是存活指令。
        let opcode = unsafe { LLVMGetInstructionOpcode(raw) };
        // SAFETY: raw 是同一存活指令；只读查询操作数数量。
        let num_ops = unsafe { LLVMGetNumOperands(raw) } as u32;
        (0..num_ops).any(|idx| {
            if opcode == LLVMOpcode::LLVMCall && inst.is_callee_operand(idx) {
                return false;
            }
            // SAFETY: idx 在指令操作数范围内。
            let operand = unsafe { LLVMGetOperand(raw, idx) };
            if operand.is_null() {
                return false;
            }
            // SAFETY: operand 是存活值。
            unsafe { LLVMGetTypeKind(LLVMTypeOf(operand)) == LLVMTypeKind::LLVMPointerTypeKind }
        })
    })
}

fn is_float_type_kind(kind: LLVMTypeKind) -> bool {
    matches!(
        kind,
        LLVMTypeKind::LLVMHalfTypeKind
            | LLVMTypeKind::LLVMFloatTypeKind
            | LLVMTypeKind::LLVMDoubleTypeKind
            | LLVMTypeKind::LLVMX86_FP80TypeKind
            | LLVMTypeKind::LLVMFP128TypeKind
            | LLVMTypeKind::LLVMPPC_FP128TypeKind
            | LLVMTypeKind::LLVMBFloatTypeKind
    )
}

fn is_basic_clone_type(kind: LLVMTypeKind) -> bool {
    matches!(
        kind,
        LLVMTypeKind::LLVMIntegerTypeKind
            | LLVMTypeKind::LLVMPointerTypeKind
            | LLVMTypeKind::LLVMStructTypeKind
            | LLVMTypeKind::LLVMArrayTypeKind
            | LLVMTypeKind::LLVMVectorTypeKind
            | LLVMTypeKind::LLVMScalableVectorTypeKind
    ) || is_float_type_kind(kind)
}

fn basic_value_from_raw<'ctx>(raw: LLVMValueRef) -> Option<BasicValueEnum<'ctx>> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: 调用方保证 raw 是有效 LLVM 值；下面仅接受 BasicValueEnum 支持的类型。
    let kind = unsafe { LLVMGetTypeKind(LLVMTypeOf(raw)) };
    if !is_basic_clone_type(kind) {
        return None;
    }
    // SAFETY: raw 非空且类型已通过基本类型白名单校验，可安全构造 BasicValueEnum 视图。
    Some(unsafe { BasicValueEnum::new(raw) })
}

fn int_const_value<'ctx>(type_ref: LLVMTypeRef, value: u64) -> Option<BasicValueEnum<'ctx>> {
    // SAFETY: type_ref 来自存活操作数的整数类型。
    let raw = unsafe { LLVMConstInt(type_ref, value, 0) };
    basic_value_from_raw(raw)
}

fn float_const_value<'ctx>(type_ref: LLVMTypeRef, value: f64) -> Option<BasicValueEnum<'ctx>> {
    // SAFETY: type_ref 来自存活操作数的浮点类型。
    let raw = unsafe { LLVMConstReal(type_ref, value) };
    basic_value_from_raw(raw)
}

fn zero_const_value<'ctx>(type_ref: LLVMTypeRef) -> Option<BasicValueEnum<'ctx>> {
    // SAFETY: type_ref 来自存活操作数的聚合/向量类型。
    let raw = unsafe { LLVMConstNull(type_ref) };
    basic_value_from_raw(raw)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OperandRole {
    Any,
    NonZeroDivisor,
    ShiftAmount,
    /// 浮点除/取模的分母：必须为非零有限值。
    NonZeroFloat,
    /// 浮点转整数的源值：必须落在目标整数可表示范围内（取 0.0 始终合法）。
    InRangeFloat,
}

/// 合成标量操作数（指针/整数/浮点），按角色避开 UB/poison。
fn synth_scalar_operand<'ctx>(
    type_ref: LLVMTypeRef,
    role: OperandRole,
    locals: &mut BTreeMap<usize, Vec<BasicValueEnum<'ctx>>>,
    scratch_ptr: Option<PointerValue<'ctx>>,
) -> Option<BasicValueEnum<'ctx>> {
    // SAFETY: type_ref 来自存活操作数。
    let kind = unsafe { LLVMGetTypeKind(type_ref) };
    match kind {
        LLVMTypeKind::LLVMPointerTypeKind => {
            let scratch_ptr = scratch_ptr?;
            // SAFETY: scratch_ptr 是存活全局指针。
            let scratch_ty = unsafe { LLVMTypeOf(scratch_ptr.as_value_ref()) };
            if scratch_ty != type_ref {
                return None;
            }
            Some(BasicValueEnum::PointerValue(scratch_ptr))
        }
        LLVMTypeKind::LLVMIntegerTypeKind => {
            // SAFETY: type_ref 是整数类型。
            let width = unsafe { LLVMGetIntTypeWidth(type_ref) } as u64;
            match role {
                OperandRole::NonZeroDivisor => {
                    if width < 2 {
                        return None;
                    }
                    let max_positive = if width >= 7 {
                        63
                    } else {
                        ((1u64 << (width - 1)) - 1).max(1)
                    };
                    let value = random_range(1..=max_positive);
                    int_const_value(type_ref, value)
                }
                OperandRole::ShiftAmount => {
                    if width <= 1 {
                        return int_const_value(type_ref, 0);
                    }
                    let value = random_range(0..width.min(64));
                    int_const_value(type_ref, value)
                }
                _ => {
                    let key = type_ref as usize;
                    if let Some(vars) = locals.get(&key)
                        && !vars.is_empty()
                        && random_range(0..2u32) == 0
                    {
                        return Some(vars[random_range(0..vars.len())]);
                    }
                    let mask = if width < 64 {
                        (1u64 << width) - 1
                    } else {
                        u64::MAX
                    };
                    let value = random::<u64>() & mask;
                    let fresh = int_const_value(type_ref, value)?;
                    locals.entry(key).or_default().push(fresh);
                    Some(fresh)
                }
            }
        }
        kind if is_float_type_kind(kind) => {
            let value = match role {
                OperandRole::NonZeroFloat => 1.0,
                OperandRole::InRangeFloat => 0.0,
                _ => 1.0 + f64::from(random::<u32>() % 100),
            };
            float_const_value(type_ref, value)
        }
        _ => None,
    }
}

/// 合成满足类型且定义良好的克隆操作数。
///
/// 指针统一指向模块内 scratch 缓冲区；整数使用已生成的局部值或随机常量；浮点使用有限常量；
/// 定长向量按标量逻辑逐 lane 合成 splat，避免对向量除/取模等角色生成零除数；
/// 可扩展向量不支持克隆（返回 `None`）；聚合类型仅在 `OperandRole::Any` 时使用零常量。
fn synth_operand<'ctx>(
    type_ref: LLVMTypeRef,
    role: OperandRole,
    locals: &mut BTreeMap<usize, Vec<BasicValueEnum<'ctx>>>,
    scratch_ptr: Option<PointerValue<'ctx>>,
) -> Option<BasicValueEnum<'ctx>> {
    // SAFETY: type_ref 来自存活操作数。
    let kind = unsafe { LLVMGetTypeKind(type_ref) };
    match kind {
        LLVMTypeKind::LLVMVectorTypeKind => {
            // SAFETY: type_ref 是定长向量类型；按元素类型合成标量后 splat。
            unsafe {
                let elem_ty = LLVMGetElementType(type_ref);
                if elem_ty.is_null() {
                    return None;
                }
                // 向量常量元素必须是常量，不能复用 locals 中的运行期指令值。
                let mut lane_locals: BTreeMap<usize, Vec<BasicValueEnum<'ctx>>> = BTreeMap::new();
                let elem = synth_scalar_operand(elem_ty, role, &mut lane_locals, scratch_ptr)?;
                let count = LLVMGetVectorSize(type_ref);
                if count == 0 {
                    return None;
                }
                let mut lanes = vec![elem.as_value_ref(); count as usize];
                let raw = LLVMConstVector(lanes.as_mut_ptr(), count);
                basic_value_from_raw(raw)
            }
        }
        LLVMTypeKind::LLVMScalableVectorTypeKind => None,
        LLVMTypeKind::LLVMStructTypeKind | LLVMTypeKind::LLVMArrayTypeKind => {
            if role == OperandRole::Any {
                zero_const_value(type_ref)
            } else {
                None
            }
        }
        _ => synth_scalar_operand(type_ref, role, locals, scratch_ptr),
    }
}

fn strip_cloned_metadata(cloned: InstructionValue<'_>) {
    let raw = cloned.as_value_ref();
    // SAFETY: cloned 是存活指令；条目数组由 LLVM 分配并通过 Dispose 释放。
    unsafe {
        let mut count: usize = 0;
        let entries = LLVMInstructionGetAllMetadataOtherThanDebugLoc(raw, &mut count);
        if !entries.is_null() {
            for index in 0..count as u32 {
                let kind = LLVMValueMetadataEntriesGetKind(entries, index);
                LLVMSetMetadata(raw, kind, std::ptr::null_mut());
            }
            LLVMDisposeValueMetadataEntries(entries);
        }
    }
    cloned.set_debug_location(None);
}

fn sanitize_cloned_flags(cloned: InstructionValue<'_>, opcode: LLVMOpcode) {
    let _ = cloned.set_no_signed_wrap_flag(false);
    let _ = cloned.set_no_unsigned_wrap_flag(false);
    let _ = cloned.set_exact_flag(false);
    let _ = cloned.set_disjoint_flag(false);
    let _ = cloned.set_same_sign_flag(false);
    let raw = cloned.as_value_ref();
    // SAFETY: cloned 是存活指令。
    unsafe {
        if LLVMCanValueUseFastMathFlags(raw) != 0 {
            LLVMSetFastMathFlags(raw, LLVMFastMathNone);
        }
        if opcode == LLVMOpcode::LLVMZExt {
            LLVMSetNNeg(raw, 0);
        }
    }
}

/// 克隆一条假块或 twin 指令并替换为安全操作数；不支持的形态返回 `None`。
fn clone_bogus_instruction<'ctx>(
    orig: InstructionValue<'ctx>,
    locals: &mut BTreeMap<usize, Vec<BasicValueEnum<'ctx>>>,
    scratch_ptr: Option<PointerValue<'ctx>>,
) -> Option<InstructionValue<'ctx>> {
    let raw = orig.as_value_ref();
    // SAFETY: orig 是存活指令。
    let opcode = unsafe { LLVMGetInstructionOpcode(raw) };
    // SAFETY: raw 是同一存活指令；只读查询操作数数量。
    let num_ops = unsafe { LLVMGetNumOperands(raw) } as u32;
    let mut replacements: Vec<(u32, BasicValueEnum<'ctx>)> = Vec::with_capacity(num_ops as usize);
    for idx in 0..num_ops {
        if opcode == LLVMOpcode::LLVMCall {
            if orig.is_callee_operand(idx) {
                continue;
            }
            if orig.is_bundle_operand(idx) {
                return None;
            }
        }
        // SAFETY: idx 在指令操作数范围内。
        let operand_raw = unsafe { LLVMGetOperand(raw, idx) };
        if operand_raw.is_null() {
            return None;
        }
        // SAFETY: operand_raw 是存活操作数。
        let type_ref = unsafe { LLVMTypeOf(operand_raw) };
        let role = match (opcode, idx) {
            (
                LLVMOpcode::LLVMUDiv
                | LLVMOpcode::LLVMSDiv
                | LLVMOpcode::LLVMURem
                | LLVMOpcode::LLVMSRem,
                1,
            ) => OperandRole::NonZeroDivisor,
            (LLVMOpcode::LLVMShl | LLVMOpcode::LLVMLShr | LLVMOpcode::LLVMAShr, 1) => {
                OperandRole::ShiftAmount
            }
            (LLVMOpcode::LLVMFDiv | LLVMOpcode::LLVMFRem, 1) => OperandRole::NonZeroFloat,
            (LLVMOpcode::LLVMFPToUI | LLVMOpcode::LLVMFPToSI, 0) => OperandRole::InRangeFloat,
            _ => OperandRole::Any,
        };
        let value = synth_operand(type_ref, role, locals, scratch_ptr)?;
        replacements.push((idx, value));
    }

    let cloned = orig.explicit_clone();
    let mut operands_ok = true;
    for (idx, value) in replacements {
        operands_ok &= cloned.set_operand(idx, value);
    }
    if !operands_ok {
        // SAFETY: cloned 尚未插入基本块，直接释放。
        unsafe { LLVMDeleteInstruction(cloned.as_value_ref()) };
        return None;
    }
    strip_cloned_metadata(cloned);
    sanitize_cloned_flags(cloned, opcode);
    if opcode == LLVMOpcode::LLVMCall {
        let _ = cloned.set_tail_call_kind(LLVMTailCallKind::LLVMTailCallKindNone);
    }
    Some(cloned)
}

/// 创建函数级私有幽灵状态全局量（i32，随机初值；经 atomic monotonic 访问以避免并发数据竞争）。
pub(crate) fn create_state_global<'ctx>(
    module: &Module<'ctx>,
    ctx: ContextRef<'ctx>,
    name: &str,
) -> GlobalValue<'ctx> {
    let i32_ty = ctx.i32_type();
    let state = module.add_global(i32_ty, None, name);
    state.set_linkage(Linkage::Internal);
    state.set_alignment(4);
    let init = i32_ty.const_int(u64::from(random::<u32>()), false);
    state.set_initializer(&init);
    state
}

/// atomic monotonic + volatile 加载 ghost_state：避免常量折叠，并保证多线程并发
/// 调用同一函数时对模块级幽灵状态的访问不构成数据竞争 UB。
fn load_ghost_state<'ctx>(
    builder: &Builder<'ctx>,
    i32_ty: IntType<'ctx>,
    ghost_state: GlobalValue<'ctx>,
) -> IntValue<'ctx> {
    let ptr: PointerValue<'ctx> = ghost_state.as_pointer_value();
    let loaded = builder
        .build_load(i32_ty, ptr, "cfe.ghost_state")
        .expect("build_load ghost_state")
        .into_int_value();
    // SAFETY: loaded 是刚由 builder 生成并插入当前块的 load 指令。
    unsafe {
        LLVMSetVolatile(loaded.as_value_ref(), 1);
        LLVMSetOrdering(
            loaded.as_value_ref(),
            LLVMAtomicOrdering::LLVMAtomicOrderingMonotonic,
        );
        LLVMSetAlignment(loaded.as_value_ref(), 4);
    }
    loaded
}

/// 将刚生成的 ghost_state store 设为 atomic monotonic + volatile。
fn mark_ghost_store_atomic(store: InstructionValue<'_>) {
    let _ = store.set_volatile(true);
    // SAFETY: store 是刚由 builder 生成并插入当前块的存活 store 指令。
    unsafe {
        LLVMSetOrdering(
            store.as_value_ref(),
            LLVMAtomicOrdering::LLVMAtomicOrderingMonotonic,
        );
        LLVMSetAlignment(store.as_value_ref(), 4);
    }
}

/// 按层级配置先随机选择恒真/恒假类别，再在对应类别内抽取一个已链接的谓词桩。
fn pick_predicate_fn<'ctx>(
    cfg: &ControlFlowEntanglementConfig,
    pred_fns: &[FunctionValue<'ctx>],
) -> (FunctionValue<'ctx>, OpaquePredicatePolarity) {
    let tier = match cfg.pred_level {
        PredLevel::Fast => OpaquePredicateTier::Fast,
        PredLevel::Medium => OpaquePredicateTier::Medium,
        PredLevel::Heavy => OpaquePredicateTier::Heavy,
        // pred_level = mixed 按 fast:medium:heavy = 4:2:1 加权随机选择（与 4/2/1 抽签一致）
        PredLevel::Mixed => match random_range(0..7u32) {
            0..=3 => OpaquePredicateTier::Fast,
            4..=5 => OpaquePredicateTier::Medium,
            _ => OpaquePredicateTier::Heavy,
        },
    };
    let wanted = if random_range(0..2u32) == 0 {
        OpaquePredicatePolarity::AlwaysTrue
    } else {
        OpaquePredicatePolarity::AlwaysFalse
    };
    let mut candidates: Vec<usize> = PREDICATES
        .iter()
        .enumerate()
        .filter(|(_, spec)| spec.tier == tier && spec.polarity == wanted)
        .map(|(idx, _)| idx)
        .collect();
    if candidates.is_empty() {
        candidates = PREDICATES
            .iter()
            .enumerate()
            .filter(|(_, spec)| spec.tier == tier)
            .map(|(idx, _)| idx)
            .collect();
    }
    let idx = candidates[random_range(0..candidates.len())];
    (pred_fns[idx], PREDICATES[idx].polarity)
}

/// 为新增前驱（真实块假边或克隆假块）补 PHI incoming（值取 `undef`，该路径运行期不可达）。
fn add_phi_incoming_for_new_predecessors<'ctx>(
    target: BasicBlock<'ctx>,
    predecessors: &[BasicBlock<'ctx>],
) {
    for inst in target.get_instructions() {
        let raw = inst.as_value_ref();
        // SAFETY: inst 是存活指令。
        let opcode = unsafe { LLVMGetInstructionOpcode(raw) };
        if opcode != LLVMOpcode::LLVMPHI {
            break;
        }
        // SAFETY: inst 是 PHI 指令，其类型即 incoming 值类型。
        let ty = unsafe { LLVMTypeOf(raw) };
        for &pred in predecessors {
            // SAFETY: raw 是存活 PHI 指令；undef 对任意首类类型合法。
            let mut undef = unsafe { LLVMGetUndef(ty) };
            let mut pred_ref = pred.as_mut_ptr();
            // SAFETY: pred 是真实前驱块且尚未列入该 PHI 的 incoming。
            unsafe {
                LLVMAddIncoming(raw, &mut undef, &mut pred_ref, 1);
            }
        }
    }
}

/// 为刚生成终结符的假块补全所有后继边对应的 PHI incoming。
fn add_phi_incoming_for_terminator_edges<'ctx>(source: BasicBlock<'ctx>) {
    let Some(term) = source.get_terminator() else {
        return;
    };
    let mut counts: Vec<(BasicBlock<'ctx>, usize)> = Vec::new();
    for k in 0..term.num_successors() {
        let Some(succ) = term.get_successor(k) else {
            continue;
        };
        let ptr = succ.as_mut_ptr() as usize;
        if let Some((_, count)) = counts
            .iter_mut()
            .find(|(bb, _)| bb.as_mut_ptr() as usize == ptr)
        {
            *count += 1;
        } else {
            counts.push((succ, 1));
        }
    }
    for (target, count) in counts {
        let preds = vec![source; count];
        add_phi_incoming_for_new_predecessors(target, &preds);
    }
}

/// 守卫边插入的共享上下文。
pub(crate) struct GuardContext<'a, 'ctx> {
    pub(crate) ctx: ContextRef<'ctx>,
    pub(crate) builder: &'a Builder<'ctx>,
    pub(crate) cfg: &'a ControlFlowEntanglementConfig,
    pub(crate) ghost_state: GlobalValue<'ctx>,
    pub(crate) scratch_ptr: Option<PointerValue<'ctx>>,
    pub(crate) pool: &'a [InstructionValue<'ctx>],
    pub(crate) twin_pool: &'a [InstructionValue<'ctx>],
    pub(crate) real_targets: &'a [BasicBlock<'ctx>],
    pub(crate) pred_fns: &'a [FunctionValue<'ctx>],
    pub(crate) simulations_used: Cell<usize>,
    /// WinEH funclet 归属缓存；插入新块或改写 CFG 后必须失效。
    pub(crate) funclet_cache: RefCell<FuncletCache>,
    /// 支配关系快照缓存；真实边插入后失效（新增块由块数自动失效）。
    pub(crate) dom_cache: RefCell<Option<DomSnapshot<'ctx>>>,
    /// 统计：真实块假边命中次数（含便宜接受）。
    pub(crate) real_edge_hits: Cell<usize>,
    /// 统计：未命中真实块、回退克隆垃圾块的次数。
    pub(crate) fallback_clones: Cell<usize>,
    /// 统计：原始真实块数超过 `MAX_SIMULATED_BLOCKS` 而放弃模拟的次数。
    pub(crate) block_gate_skips: Cell<usize>,
    /// 统计：SSA 支配模拟预算是否曾耗尽。
    pub(crate) budget_exhausted: Cell<bool>,
}

/// 将 `prev -> real_next` 的无条件边改写为不透明谓词守卫的条件边。
///
/// 按概率选择同函数真实块或克隆垃圾块作为假目标；每个垃圾块簇生成
/// `BOGUS_MIN_BLOCKS..=BOGUS_MAX_BLOCKS` 个克隆块，函数级总块数上限由调用方控制。
/// 成功返回新增的垃圾块数量（真实块假边为 0）；源块缺少终结符时返回 `None` 且不修改 IR。
pub(crate) fn insert_opaque_guarded_edge<'ctx>(
    g: &GuardContext<'_, 'ctx>,
    func: FunctionValue<'ctx>,
    prev: BasicBlock<'ctx>,
    real_next: BasicBlock<'ctx>,
    suffix: &str,
) -> Option<usize> {
    let ctx = g.ctx;
    let builder = g.builder;
    let cfg = g.cfg;
    let ghost_state = g.ghost_state;
    let pool = g.pool;
    let pred_fns = g.pred_fns;
    let i32_ty = ctx.i32_type();
    let i64_ty = ctx.i64_type();
    let ghost_ptr: PointerValue<'ctx> = ghost_state.as_pointer_value();

    let term = prev.get_terminator()?;

    // 真实块假边目标必须在改写前按当前 CFG 选出，此时 prev 仍保留原无条件边。
    let real_target = if cfg.real_block_pct > 0 && random_range(1..=100u8) <= cfg.real_block_pct {
        choose_real_target(g, func, prev, real_next)
    } else {
        None
    };
    let using_real_target = real_target.is_some();
    if !using_real_target {
        g.fallback_clones.set(g.fallback_clones.get() + 1);
    }

    // 真实块模式不生成垃圾块；否则按内部 rich 拓扑档位生成固定范围的垃圾块。
    let num_bogus = if using_real_target {
        0
    } else {
        random_range(BOGUS_MIN_BLOCKS..=BOGUS_MAX_BLOCKS)
    };

    let mut bogus_blocks: Vec<BasicBlock<'ctx>> = Vec::with_capacity(num_bogus);
    let mut layout_anchor = prev;
    for i in 0..num_bogus {
        let bogus = ctx.append_basic_block(func, &format!("{BOGUS_BLOCK_PREFIX}{suffix}_{i}"));
        if SCATTER_LAYOUT && !g.real_targets.is_empty() {
            let anchor = g.real_targets[random_range(0..g.real_targets.len())];
            let _ = bogus.move_after(anchor);
        } else {
            let _ = bogus.move_after(layout_anchor);
            layout_anchor = bogus;
        }
        bogus_blocks.push(bogus);
    }
    let fake_target = match real_target {
        Some(target) => target,
        None => bogus_blocks[0],
    };

    // 保留原终结符直到守卫分支就绪：funclet 内的谓词调用需要用 raw builder 插到
    // 状态混合指令之后、原终结符之前，才能携带 "funclet" operand bundle。
    builder.position_before(&term);
    let ghost_val = load_ghost_state(builder, i32_ty, ghost_state);
    // 随机化状态混合模板，避免所有守卫共享完全相同的 load→xor→zx→call 序列。
    let mixed32 = match random_range(0..4u32) {
        0 => builder
            .build_xor(
                ghost_val,
                i32_ty.const_int(u64::from(random::<u32>()), false),
                "cfe.x",
            )
            .expect("xor state"),
        1 => builder
            .build_int_add(
                ghost_val,
                i32_ty.const_int(u64::from(random::<u32>()), false),
                "cfe.xa",
            )
            .expect("add state"),
        2 => builder
            .build_int_mul(
                ghost_val,
                i32_ty.const_int(u64::from(random::<u32>() | 1), false),
                "cfe.xm",
            )
            .expect("mul state"),
        _ => {
            let t = builder
                .build_xor(
                    ghost_val,
                    i32_ty.const_int(u64::from(random::<u32>()), false),
                    "cfe.x1",
                )
                .expect("xor state");
            builder
                .build_int_add(
                    t,
                    i32_ty.const_int(u64::from(random::<u32>()), false),
                    "cfe.x2",
                )
                .expect("add state")
        }
    };
    let ext64 = if random_range(0..2u32) == 0 {
        builder
            .build_int_z_extend(mixed32, i64_ty, "cfe.x64")
            .expect("zext state to i64")
    } else {
        builder
            .build_int_s_extend(mixed32, i64_ty, "cfe.x64s")
            .expect("sext state to i64")
    };
    let x64 = if random_range(0..2u32) == 0 {
        ext64
    } else {
        builder
            .build_xor(ext64, i64_ty.const_int(random::<u64>(), false), "cfe.xm64")
            .expect("xor state64")
    };
    let (pred_fn, polarity) = pick_predicate_fn(cfg, pred_fns);
    // 守卫调用必须保证不 unwind（谓词桩本身为 nounwind），避免改变 invoke 正常路径语义；
    // funclet 内还必须携带 "funclet" operand bundle，因此统一走 raw 构建路径。
    let nounwind = ctx.create_enum_attribute(Attribute::get_named_enum_kind_id("nounwind"), 0);
    let call = {
        let mut cache = g.funclet_cache.borrow_mut();
        // SAFETY: prev 属于当前函数，term 是 prev 内的存活终结符，x64 是同一
        // LLVMContext 中的存活值；调用插在 term 之前。
        let call_ref = unsafe {
            cache.build_call(
                ctx.raw(),
                pred_fn.as_value_ref(),
                &mut [x64.as_value_ref()],
                term.as_value_ref(),
                prev.as_mut_ptr(),
                c"cfe.pred",
            )
        }
        .expect("call opaque predicate");
        // SAFETY: call_ref 是刚插入 prev 的存活调用指令。
        let inst = unsafe { InstructionValue::new(call_ref) };
        let call = CallSiteValue::try_from(inst).expect("opaque predicate call site");
        call.add_attribute(AttributeLoc::Function, nounwind);
        call
    };
    let result = call.try_as_basic_value().unwrap_basic().into_int_value();
    let invert = random_range(0..2u32) == 0;
    let cmp_pred = if invert {
        IntPredicate::EQ
    } else {
        IntPredicate::NE
    };
    let cond = builder
        .build_int_compare(
            cmp_pred,
            result,
            result.get_type().const_zero(),
            "cfe.pred.cmp",
        )
        .expect("predicate cmp");
    // 恒真/恒假谓词与是否取反共同决定真实边所在分支标签顺序；假目标始终位于
    // 运行期不会进入的一侧，不改变语义。
    let real_on_true = polarity.as_bool() ^ invert;
    let (true_target, false_target) = if real_on_true {
        (real_next, fake_target)
    } else {
        (fake_target, real_next)
    };
    term.erase_from_basic_block();
    builder.position_at_end(prev);
    builder
        .build_conditional_branch(cond, true_target, false_target)
        .expect("guarded branch");

    // 守卫边已改写 CFG。真实边不新增块；不能只靠块数判断支配快照是否过期。
    g.funclet_cache.borrow_mut().invalidate(func.as_value_ref());
    g.invalidate_dom_cache();

    if let Some(target) = real_target {
        // 真实块假边为真实目标新增了一条前驱边；目标含 PHI 时补 incoming。
        add_phi_incoming_for_new_predecessors(target, &[prev]);
    }

    let want_multi_exit = FAKE_MULTI_EXIT_PCT > 0 && random_range(1..=100u8) <= FAKE_MULTI_EXIT_PCT;
    let want_backedge = FAKE_BACKEDGE_PCT > 0 && random_range(1..=100u8) <= FAKE_BACKEDGE_PCT;

    for (i, &bogus) in bogus_blocks.iter().enumerate() {
        builder.position_at_end(bogus);
        let ghost_val = load_ghost_state(builder, i32_ty, ghost_state);

        // SAFETY: ghost_val 是刚生成的存活 load 值。
        let i32_ty_ptr = unsafe { LLVMTypeOf(ghost_val.as_value_ref()) } as usize;
        let mut locals: BTreeMap<usize, Vec<BasicValueEnum<'ctx>>> = BTreeMap::new();
        locals.entry(i32_ty_ptr).or_default().push(ghost_val.into());

        let bogus_inst_count = random_range(3..=8usize);
        if !pool.is_empty() {
            for j in 0..bogus_inst_count {
                let orig = pool[random_range(0..pool.len())];
                let Some(cloned) = clone_bogus_instruction(orig, &mut locals, g.scratch_ptr) else {
                    continue;
                };
                // SAFETY: cloned 是刚克隆并完成操作数替换的存活指令。
                let cloned_ty = unsafe { LLVMTypeOf(cloned.as_value_ref()) };
                // SAFETY: cloned_ty 来自刚克隆的存活指令；只读查询类型类别。
                let result_kind = unsafe { LLVMGetTypeKind(cloned_ty) };
                let name = format!("cfe.gbg.{i}_{j}");
                if result_kind == LLVMTypeKind::LLVMVoidTypeKind {
                    builder.insert_instruction(&cloned, None);
                } else {
                    builder.insert_instruction(&cloned, Some(&name));
                }
                if result_kind == LLVMTypeKind::LLVMIntegerTypeKind {
                    // SAFETY: cloned 已插入当前块且结果为基本整数类型。
                    let cloned_val = unsafe { BasicValueEnum::new(cloned.as_value_ref()) };
                    locals
                        .entry(cloned_ty as usize)
                        .or_default()
                        .push(cloned_val);
                }
            }
        }

        // 回写 ghost_state，防止垃圾指令链被 DCE。
        let final_val: IntValue<'ctx> = match locals.get(&i32_ty_ptr).and_then(|vars| vars.last()) {
            Some(BasicValueEnum::IntValue(v)) => *v,
            _ => ghost_val,
        };
        let mixed = builder
            .build_xor(
                final_val,
                i32_ty.const_int(u64::from(random::<u32>()), false),
                "cfe.garbage.end",
            )
            .expect("xor garbage tail");
        let store = builder
            .build_store(ghost_ptr, mixed)
            .expect("store ghost_state");
        mark_ghost_store_atomic(store);

        let next_bogus = bogus_blocks.get(i + 1).copied();
        match next_bogus {
            Some(next) => match random_range(0..4u32) {
                0 => {
                    builder.build_unconditional_branch(next).expect("bogus br");
                }
                1 => {
                    let fake = builder
                        .build_int_compare(
                            IntPredicate::EQ,
                            mixed,
                            i32_ty.const_int(u64::from(random::<u32>() % 256), false),
                            "cfe.gbg.cond",
                        )
                        .expect("bogus cmp");
                    builder
                        .build_conditional_branch(fake, next, real_next)
                        .expect("bogus condbr");
                }
                2 => {
                    let fake = builder
                        .build_int_compare(
                            IntPredicate::UGT,
                            mixed,
                            i32_ty.const_int(u64::from(random::<u32>() % 128), false),
                            "cfe.gbg.cond2",
                        )
                        .expect("bogus cmp");
                    builder
                        .build_conditional_branch(fake, real_next, next)
                        .expect("bogus condbr");
                }
                _ => {
                    let value = random::<u64>() % 1024;
                    let cases = [(i32_ty.const_int(value, false), real_next)];
                    builder
                        .build_switch(mixed, next, &cases)
                        .expect("bogus switch");
                }
            },
            None => {
                let mut exits: Vec<BasicBlock<'ctx>> = vec![real_next];
                if want_multi_exit {
                    for _ in 0..2 {
                        let mut excluded: Vec<BasicBlock<'ctx>> = exits.clone();
                        excluded.push(prev);
                        let Some(extra) = choose_safe_real_target(g, func, bogus, &excluded) else {
                            break;
                        };
                        exits.push(extra);
                    }
                }
                let mut alt = bogus_blocks[0];
                if want_backedge && can_add_edge(g, func, bogus, prev) {
                    alt = prev;
                }
                if !exits
                    .iter()
                    .any(|exit| exit.as_mut_ptr() == alt.as_mut_ptr())
                {
                    exits.push(alt);
                }

                // 保证至少有两个不同目标，避免可被一步折叠的退化终结符。
                if exits.len() < 2 {
                    exits.push(bogus_blocks[0]);
                }
                // 存在额外真实出口或回边时优先使用 switch，保证所有已选出口都被纳入；
                // 只有两个出口时才随机使用 condbr / switch，二者都会保留全部出口。
                if exits.len() >= 3 || (exits.len() == 2 && random_range(0..2u32) == 0) {
                    let default_target = exits[0];
                    let mut cases: Vec<(IntValue<'ctx>, BasicBlock<'ctx>)> =
                        Vec::with_capacity(exits.len().saturating_sub(1));
                    let mut used_cases: Vec<u64> = Vec::with_capacity(exits.len());
                    for &target in &exits[1..] {
                        let value = loop {
                            let candidate = random::<u64>() % 1024;
                            if !used_cases.contains(&candidate) {
                                used_cases.push(candidate);
                                break candidate;
                            }
                        };
                        cases.push((i32_ty.const_int(value, false), target));
                    }
                    builder
                        .build_switch(mixed, default_target, &cases)
                        .expect("bogus switch");
                } else {
                    let fake = builder
                        .build_int_compare(
                            IntPredicate::EQ,
                            mixed,
                            i32_ty.const_int(u64::from(random::<u32>() & 0xFF), false),
                            "cfe.gbg.cond",
                        )
                        .expect("bogus cmp");
                    builder
                        .build_conditional_branch(fake, exits[0], exits[1])
                        .expect("bogus condbr");
                }
            }
        }

        // 新假块的所有后继边都可能是真实目标的前驱；按后继边数补 PHI incoming。
        add_phi_incoming_for_terminator_edges(bogus);
        // 多出口 / 回边不改变块数，下一站点不能复用落地前的支配快照。
        g.invalidate_dom_cache();
    }

    Some(num_bogus)
}

/// 创建一个指向 `target` 的无条件跳转 trampoline 块。
pub(crate) fn create_trampoline<'ctx>(
    ctx: ContextRef<'ctx>,
    builder: &Builder<'ctx>,
    func: FunctionValue<'ctx>,
    target: BasicBlock<'ctx>,
    name: &str,
) -> BasicBlock<'ctx> {
    let tramp = ctx.append_basic_block(func, name);
    builder.position_at_end(tramp);
    builder
        .build_unconditional_branch(target)
        .expect("trampoline br");
    tramp
}

fn rebuild_phi_with_incoming<'ctx>(
    builder: &Builder<'ctx>,
    phi: InstructionValue<'ctx>,
    values: &mut [LLVMValueRef],
    blocks: &mut [LLVMBasicBlockRef],
) {
    let raw = phi.as_value_ref();
    // SAFETY: raw 是存活 PHI；用新的 incoming 列表重建并替换原 PHI。
    unsafe {
        let ty = LLVMTypeOf(raw);
        builder.position_before(&phi);
        let new_raw = LLVMBuildPhi(builder.as_mut_ptr(), ty, c"".as_ptr());
        LLVMAddIncoming(
            new_raw,
            values.as_mut_ptr(),
            blocks.as_mut_ptr(),
            values.len() as u32,
        );
        LLVMReplaceAllUsesWith(raw, new_raw);
    }
    phi.erase_from_basic_block();
}

/// 将 `target` 中所有 PHI 的 incoming 前驱 `old_pred` 替换为 `new_pred`（保留 incoming 值）。
pub(crate) fn replace_phi_predecessor<'ctx>(
    builder: &Builder<'ctx>,
    target: BasicBlock<'ctx>,
    old_pred: BasicBlock<'ctx>,
    new_pred: BasicBlock<'ctx>,
) {
    let phis: Vec<InstructionValue<'ctx>> = target
        .get_instructions()
        .take_while(|inst| {
            // SAFETY: inst 是存活指令。
            (unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) }) == LLVMOpcode::LLVMPHI
        })
        .collect();
    for phi in phis {
        let raw = phi.as_value_ref();
        // SAFETY: phi 是存活 PHI 指令。
        let count = unsafe { LLVMCountIncoming(raw) };
        let mut values = Vec::with_capacity(count as usize);
        let mut blocks = Vec::with_capacity(count as usize);
        let mut changed = false;
        for i in 0..count {
            // SAFETY: i 在 incoming 范围内。
            let value = unsafe { LLVMGetIncomingValue(raw, i) };
            // SAFETY: 同一存活 PHI 与合法索引；只读取得对应 incoming 前驱块。
            let block = unsafe { LLVMGetIncomingBlock(raw, i) };
            values.push(value);
            if block == old_pred.as_mut_ptr() {
                blocks.push(new_pred.as_mut_ptr());
                changed = true;
            } else {
                blocks.push(block);
            }
        }
        if changed {
            rebuild_phi_with_incoming(builder, phi, &mut values, &mut blocks);
        }
    }
}

/// 为新增前驱 `new_pred` 复制 `existing_pred` 对应的全部 PHI incoming（值保持不变）。
pub(crate) fn duplicate_phi_incoming_for_new_predecessor<'ctx>(
    builder: &Builder<'ctx>,
    target: BasicBlock<'ctx>,
    existing_pred: BasicBlock<'ctx>,
    new_pred: BasicBlock<'ctx>,
) {
    let phis: Vec<InstructionValue<'ctx>> = target
        .get_instructions()
        .take_while(|inst| {
            // SAFETY: inst 是存活指令。
            (unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) }) == LLVMOpcode::LLVMPHI
        })
        .collect();
    for phi in phis {
        let raw = phi.as_value_ref();
        // SAFETY: phi 是存活 PHI 指令。
        let count = unsafe { LLVMCountIncoming(raw) };
        let mut values = Vec::with_capacity((count as usize) * 2);
        let mut blocks = Vec::with_capacity((count as usize) * 2);
        let mut changed = false;
        for i in 0..count {
            // SAFETY: i 在 incoming 范围内。
            let value = unsafe { LLVMGetIncomingValue(raw, i) };
            // SAFETY: 同一存活 PHI 与合法索引；只读取得对应 incoming 前驱块。
            let block = unsafe { LLVMGetIncomingBlock(raw, i) };
            values.push(value);
            blocks.push(block);
            if block == existing_pred.as_mut_ptr() {
                values.push(value);
                blocks.push(new_pred.as_mut_ptr());
                changed = true;
            }
        }
        if changed {
            rebuild_phi_with_incoming(builder, phi, &mut values, &mut blocks);
        }
    }
}

/// 将 `prev -> real_next` 改写为运行期可变的“语义双胞胎”分支：
/// 真/假两侧最终都到达 `real_next`，其中一侧经过包含纯计算的 twin 块。
///
/// 运行期条件来自 volatile state 的最低位，并在每次执行时翻转 state，使两条路径
/// 都可能在不同调用中被实际执行；PHI incoming 会为 twin 新前驱复制原值。
/// 返回新增块数（成功为 1），源/目标非法时返回 `None`。
pub(crate) fn insert_runtime_twin_edge<'ctx>(
    g: &GuardContext<'_, 'ctx>,
    func: FunctionValue<'ctx>,
    prev: BasicBlock<'ctx>,
    real_next: BasicBlock<'ctx>,
    suffix: &str,
) -> Option<usize> {
    if prev.as_mut_ptr() == real_next.as_mut_ptr() {
        return None;
    }
    let ctx = g.ctx;
    let builder = g.builder;
    let ghost_state = g.ghost_state;
    let i32_ty = ctx.i32_type();
    let ghost_ptr: PointerValue<'ctx> = ghost_state.as_pointer_value();
    prev.get_terminator()?;

    let twin = ctx.append_basic_block(func, &format!("{BOGUS_BLOCK_PREFIX}{suffix}_tw"));
    // 新 twin 块接入 CFG 后 funclet 归属需要重建。
    g.funclet_cache.borrow_mut().invalidate(func.as_value_ref());
    if let Some(term) = prev.get_terminator() {
        term.erase_from_basic_block();
    }

    builder.position_at_end(prev);
    let state = load_ghost_state(builder, i32_ty, ghost_state);
    let toggled = builder
        .build_xor(state, i32_ty.const_int(1, false), "cfe.tw.toggle")
        .expect("xor twin state");
    let store = builder
        .build_store(ghost_ptr, toggled)
        .expect("store twin state");
    mark_ghost_store_atomic(store);
    let bit = builder
        .build_and(state, i32_ty.const_int(1, false), "cfe.tw.bit")
        .expect("and twin state");
    let cond = builder
        .build_int_compare(
            IntPredicate::EQ,
            bit,
            bit.get_type().const_zero(),
            "cfe.tw.cmp",
        )
        .expect("twin cmp");
    let (true_target, false_target) = if random_range(0..2u32) == 0 {
        (twin, real_next)
    } else {
        (real_next, twin)
    };
    builder
        .build_conditional_branch(cond, true_target, false_target)
        .expect("twin branch");

    builder.position_at_end(twin);
    let twin_state = load_ghost_state(builder, i32_ty, ghost_state);
    // SAFETY: twin_state 是刚生成的存活 load 值。
    let i32_ty_ptr = unsafe { LLVMTypeOf(twin_state.as_value_ref()) } as usize;
    let mut locals: BTreeMap<usize, Vec<BasicValueEnum<'ctx>>> = BTreeMap::new();
    locals
        .entry(i32_ty_ptr)
        .or_default()
        .push(twin_state.into());

    let twin_inst_count = random_range(2..=5usize);
    if !g.twin_pool.is_empty() {
        for j in 0..twin_inst_count {
            let orig = g.twin_pool[random_range(0..g.twin_pool.len())];
            let Some(cloned) = clone_bogus_instruction(orig, &mut locals, g.scratch_ptr) else {
                continue;
            };
            // SAFETY: cloned 是刚克隆并完成操作数替换的存活指令。
            let cloned_ty = unsafe { LLVMTypeOf(cloned.as_value_ref()) };
            // SAFETY: cloned_ty 来自刚克隆的存活指令；只读查询类型类别。
            let result_kind = unsafe { LLVMGetTypeKind(cloned_ty) };
            let name = format!("cfe.twop.{j}");
            if result_kind == LLVMTypeKind::LLVMVoidTypeKind {
                builder.insert_instruction(&cloned, None);
            } else {
                builder.insert_instruction(&cloned, Some(&name));
            }
            if result_kind == LLVMTypeKind::LLVMIntegerTypeKind {
                // SAFETY: cloned 已插入当前块且结果为基本整数类型。
                let cloned_val = unsafe { BasicValueEnum::new(cloned.as_value_ref()) };
                locals
                    .entry(cloned_ty as usize)
                    .or_default()
                    .push(cloned_val);
            }
        }
    }

    let final_val: IntValue<'ctx> = match locals.get(&i32_ty_ptr).and_then(|vars| vars.last()) {
        Some(BasicValueEnum::IntValue(v)) => *v,
        _ => twin_state,
    };
    let mixed = builder
        .build_xor(
            final_val,
            i32_ty.const_int(u64::from(random::<u32>()), false),
            "cfe.tw.mix",
        )
        .expect("xor twin tail");
    let twin_store = builder
        .build_store(ghost_ptr, mixed)
        .expect("store twin tail");
    mark_ghost_store_atomic(twin_store);
    builder
        .build_unconditional_branch(real_next)
        .expect("twin br");

    duplicate_phi_incoming_for_new_predecessor(builder, real_next, prev, twin);
    Some(1)
}
