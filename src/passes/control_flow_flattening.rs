// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/control_flow_flattening.rs

//! PRNG 控制流平坦化：把函数切分为状态机分发器，switch 条件由函数外
//! `lib-unknown-rand` helper 推进栈上 PRNG 状态生成。

use std::collections::BTreeSet;

use lib_unknown::rand::core::{random, random_range};
use llvm_pass::inkwell::AddressSpace;
use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::builder::Builder;
use llvm_pass::inkwell::context::ContextRef;
use llvm_pass::inkwell::module::Module;
use llvm_pass::inkwell::types::IntType;
use llvm_pass::inkwell::values::{
    AsValueRef, BasicValue, BasicValueEnum, CallSiteValue, FunctionValue, InstructionValue,
    IntValue, Operand, PointerValue,
};
#[allow(deprecated)]
use llvm_pass::llvm_sys::core::LLVMIsABranchInst;
use llvm_pass::llvm_sys::core::{
    LLVMAddIncoming, LLVMAliasGetAliasee, LLVMBuildPhi, LLVMCountIncoming,
    LLVMCountStructElementTypes, LLVMDeleteBasicBlock, LLVMDisposeMessage,
    LLVMGetBlockAddressFunction, LLVMGetCalledValue, LLVMGetElementType, LLVMGetFirstUse,
    LLVMGetIncomingBlock, LLVMGetIncomingValue, LLVMGetInstructionOpcode, LLVMGetInstructionParent,
    LLVMGetNextInstruction, LLVMGetNextUse, LLVMGetNumOperands, LLVMGetOperand, LLVMGetPoison,
    LLVMGetTailCallKind, LLVMGetTypeKind, LLVMGetUser, LLVMGetValueKind, LLVMIsAConstant,
    LLVMIsAFunction, LLVMIsAGlobalAlias, LLVMIsAInstruction, LLVMIsASwitchInst, LLVMIsOpaqueStruct,
    LLVMPrintValueToString, LLVMReplaceAllUsesWith, LLVMSetAlignment, LLVMSetVolatile,
    LLVMStructGetTypeAtIndex, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::{LLVMTypeRef, LLVMValueRef};
use llvm_pass::llvm_sys::{LLVMOpcode, LLVMTailCallKind, LLVMTypeKind, LLVMValueKind};
use llvm_pass::{BasicBlockExt, InstructionExt, ModulePass, ModuleRef, PreservedAnalyses};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::utils::conf::CONFIG;
use crate::utils::conf::control_flow_flattening::{CffDispatch, ControlFlowFlatteningConfig};
use crate::utils::conf::target_func::{FuncSymbol, PassRule, TargetDecision};
use crate::utils::ir_utils::{CffRngFamily, LinkOptions, cff_helper_ir, link_ir_to_module};
use crate::*;

pub const PASS_NAME: &str = "ControlFlowFlattening";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "control_flow_flattening";
/// 目标函数入口栈上 PRNG 状态槽大小与对齐（覆盖全部 helper 的 `CffState`）。
const STATE_SLOT_SIZE: u32 = 256;
const STATE_SLOT_ALIGN: u32 = 16;

#[derive(Clone, Copy)]
struct HelperFns<'ctx> {
    init: FunctionValue<'ctx>,
    peek: FunctionValue<'ctx>,
    consume: FunctionValue<'ctx>,
}

struct PlannedFunction {
    func_name: String,
    family: CffRngFamily,
    cfg: ControlFlowFlatteningConfig,
    blocks: usize,
}

/// 按配置选择 PRNG 调度器。
fn select_family(cfg: &ControlFlowFlatteningConfig) -> CffRngFamily {
    match cfg.dispatch {
        CffDispatch::SplitMix64 => CffRngFamily::SplitMix64,
        CffDispatch::Xoshiro => CffRngFamily::Xoshiro,
        CffDispatch::Cwg => CffRngFamily::Cwg,
    }
}

/// 按原函数基本块数百分比计算诱饵 case 数量（向上取整）。
fn decoy_case_count(blocks: usize, pct: u8) -> usize {
    if pct == 0 {
        return 0;
    }
    blocks.saturating_mul(usize::from(pct)).div_ceil(100)
}

/// 指令结果是否在 `bb` 外部或 PHI 节点中被使用。
fn value_escapes(inst: InstructionValue<'_>, bb: BasicBlock<'_>) -> bool {
    let mut use_ref = unsafe { LLVMGetFirstUse(inst.as_value_ref()) };
    while !use_ref.is_null() {
        let user = unsafe { LLVMGetUser(use_ref) };
        let inst_user = unsafe { LLVMIsAInstruction(user) };
        if inst_user.is_null() {
            return true;
        }
        let user_bb = unsafe { LLVMGetInstructionParent(inst_user) };
        if user_bb != bb.as_mut_ptr()
            || unsafe { LLVMGetInstructionOpcode(inst_user) } == LLVMOpcode::LLVMPHI
        {
            return true;
        }
        use_ref = unsafe { LLVMGetNextUse(use_ref) };
    }
    false
}

/// 将 entry 块内的静态 alloca 归位到入口块头部。
///
/// `isStaticAlloca()` 仅对 entry 块内的常量大小 alloca 为真；含其他块 alloca
/// 的函数已由 `should_skip_shape` 整函数跳过，避免 `fix_stack` 破坏其结构约束。
fn hoist_static_allocas(func: FunctionValue<'_>) {
    let Some(entry) = func.get_first_basic_block() else {
        return;
    };
    let Some(anchor) = entry.first_insertion_pt() else {
        return;
    };
    let mut allocas = Vec::new();
    for bb in func.get_basic_blocks() {
        for inst in bb.get_instructions() {
            if unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) } == LLVMOpcode::LLVMAlloca
                && inst.is_static_alloca()
            {
                allocas.push(inst);
            }
        }
    }
    for alloca in allocas {
        if alloca.as_value_ref() == anchor.as_value_ref() {
            continue;
        }
        alloca.move_before(anchor);
    }
}

/// 将降级栈槽的全部 load/store 标记为 volatile，避免后续 SROA/mem2reg 把
/// 栈槽重新提升为 SSA（会使分发器静态路径出现未初始化读 / `undef` PHI）。
fn mark_slot_accesses_volatile(slot: PointerValue<'_>) {
    let mut use_ref = unsafe { LLVMGetFirstUse(slot.as_value_ref()) };
    while !use_ref.is_null() {
        let user = unsafe { LLVMGetUser(use_ref) };
        let inst = unsafe { LLVMIsAInstruction(user) };
        if !inst.is_null() {
            let opcode = unsafe { LLVMGetInstructionOpcode(inst) };
            if matches!(opcode, LLVMOpcode::LLVMLoad | LLVMOpcode::LLVMStore) {
                // SAFETY: user 已确认为 load/store 指令。
                unsafe { LLVMSetVolatile(inst, 1) };
            }
        }
        use_ref = unsafe { LLVMGetNextUse(use_ref) };
    }
}

/// 把 PHI 与跨块使用的指令降级到栈槽，直到函数内部不再存在跨块 SSA 依赖。
fn fix_stack(func: FunctionValue<'_>, max_iters: usize) -> bool {
    let Some(entry) = func.get_first_basic_block() else {
        return false;
    };
    let mut rounds = 0usize;
    loop {
        let mut phis = Vec::new();
        let mut regs = Vec::new();
        for bb in func.get_basic_blocks() {
            for inst in bb.get_instructions() {
                let opcode = unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) };
                if opcode == LLVMOpcode::LLVMPHI {
                    phis.push(inst);
                } else if !(opcode == LLVMOpcode::LLVMAlloca && bb == entry)
                    && (value_escapes(inst, bb) || inst.is_used_outside_of_block(bb))
                {
                    regs.push(inst);
                }
            }
        }

        // 无使用者的 PHI 会被 LLVM DemotePHIToStack 直接删除并返回空指针，
        // 这里先迭代清理（可能级联使其他 PHI/指令变为无使用者），避免
        // wrapper 断言失败，同时避免残留 PHI 在 CFG 改写后与新的前驱不匹配。
        loop {
            let mut alive = Vec::with_capacity(phis.len());
            let mut erased_any = false;
            for phi in phis {
                if unsafe { LLVMGetFirstUse(phi.as_value_ref()) }.is_null() {
                    phi.erase_from_basic_block();
                    erased_any = true;
                } else {
                    alive.push(phi);
                }
            }
            phis = alive;
            if !erased_any {
                break;
            }
        }
        regs.retain(|inst| !unsafe { LLVMGetFirstUse(inst.as_value_ref()) }.is_null());

        if regs.is_empty() && phis.is_empty() {
            return true;
        }
        if rounds >= max_iters {
            return false;
        }
        rounds += 1;
        let insert_pt = entry.first_insertion_pt();
        for inst in regs {
            // SAFETY: inst 来自存活基本块的非终结指令且仍有使用者；
            // insert_pt 属于入口块或为空。
            if let Some(slot) = unsafe { inst.demote_reg_to_stack(true, insert_pt) } {
                mark_slot_accesses_volatile(slot);
            }
        }
        for phi in phis {
            // SAFETY: phi 已由 opcode 确认是 PHINode 且仍有使用者。
            let slot = unsafe { phi.demote_phi_to_stack(insert_pt) };
            mark_slot_accesses_volatile(slot);
        }
    }
}

fn function_has_enum_attribute(func: FunctionValue<'_>, name: &str) -> bool {
    let kind = Attribute::get_named_enum_kind_id(name);
    func.get_enum_attribute(AttributeLoc::Function, kind)
        .is_some()
}

/// 递归判断指令结果类型是否可安全降级为同类型栈槽。
///
/// target extension / x86_amx 等类型不能作为 alloca/load/store 载体，且可能
/// 嵌在聚合类型中；必须在 `fix_stack`/`DemoteRegToStack` 前整函数跳过。
fn llvm_type_supports_stack_slot(ty: LLVMTypeRef, depth: u32) -> bool {
    const MAX_TYPE_DEPTH: u32 = 64;
    if ty.is_null() || depth > MAX_TYPE_DEPTH {
        return false;
    }
    // SAFETY: ty 来自指令结果类型或递归取得的有效子类型。
    let kind = unsafe { LLVMGetTypeKind(ty) };
    match kind {
        LLVMTypeKind::LLVMVoidTypeKind
        | LLVMTypeKind::LLVMHalfTypeKind
        | LLVMTypeKind::LLVMFloatTypeKind
        | LLVMTypeKind::LLVMDoubleTypeKind
        | LLVMTypeKind::LLVMX86_FP80TypeKind
        | LLVMTypeKind::LLVMFP128TypeKind
        | LLVMTypeKind::LLVMPPC_FP128TypeKind
        | LLVMTypeKind::LLVMBFloatTypeKind
        | LLVMTypeKind::LLVMIntegerTypeKind
        | LLVMTypeKind::LLVMPointerTypeKind => true,
        LLVMTypeKind::LLVMArrayTypeKind
        | LLVMTypeKind::LLVMVectorTypeKind
        | LLVMTypeKind::LLVMScalableVectorTypeKind => {
            // SAFETY: 已按类型 kind 确认是数组/向量；读取元素类型只读。
            let elem = unsafe { LLVMGetElementType(ty) };
            llvm_type_supports_stack_slot(elem, depth + 1)
        }
        LLVMTypeKind::LLVMStructTypeKind => {
            // SAFETY: 已确认是 struct 类型；opaque struct 不可作为值类型，保守拒绝。
            if unsafe { LLVMIsOpaqueStruct(ty) } != 0 {
                return false;
            }
            let count = unsafe { LLVMCountStructElementTypes(ty) };
            (0..count).all(|idx| {
                // SAFETY: idx < count，类型有效。
                let elem = unsafe { LLVMStructGetTypeAtIndex(ty, idx) };
                llvm_type_supports_stack_slot(elem, depth + 1)
            })
        }
        _ => false,
    }
}

/// 指令结果类型是否可安全降级为栈槽。
fn instruction_result_type_supports_stack_slot(inst: InstructionValue<'_>) -> bool {
    // SAFETY: inst 是存活指令，LLVMTypeOf 对无效/void 指令也返回有效类型。
    let ty = unsafe { LLVMTypeOf(inst.as_value_ref()) };
    llvm_type_supports_stack_slot(ty, 0)
}

/// 解析调用目标；穿透 GlobalAlias 链，返回可确认的函数值。
fn resolve_called_function<'ctx>(inst: InstructionValue<'ctx>) -> Option<FunctionValue<'ctx>> {
    // SAFETY: 调用方仅在 Call 指令上调用；LLVMGetCalledValue 读取被调操作数。
    let mut raw = unsafe { LLVMGetCalledValue(inst.as_value_ref()) };
    for _ in 0..64 {
        if raw.is_null() {
            return None;
        }
        // SAFETY: raw 是有效 ValueRef；LLVMIsAFunction 只读类型判定。
        if !unsafe { LLVMIsAFunction(raw) }.is_null() {
            // SAFETY: 已确认 raw 是 Function 值。
            return unsafe { FunctionValue::new(raw) };
        }
        // SAFETY: 只读判定 raw 是否为 GlobalAlias。
        let alias = unsafe { LLVMIsAGlobalAlias(raw) };
        if alias.is_null() {
            return None;
        }
        // SAFETY: alias 是有效 GlobalAlias；读取 aliasee 不改变 IR。
        raw = unsafe { LLVMAliasGetAliasee(alias) };
    }
    None
}

/// 若指令是直接调用（含 GlobalAlias 链），返回被调函数名。
fn called_function_name(inst: InstructionValue<'_>) -> Option<String> {
    let callee = resolve_called_function(inst)?;
    Some(callee.get_name().to_string_lossy().into_owned())
}

/// 调用点或其被调函数（含 GlobalAlias 链）是否声明了 `returns_twice`。
fn call_is_returns_twice(inst: InstructionValue<'_>) -> bool {
    let Ok(call) = CallSiteValue::try_from(inst) else {
        return false;
    };
    let kind = Attribute::get_named_enum_kind_id("returns_twice");
    call.get_enum_attribute(AttributeLoc::Function, kind)
        .is_some()
        || resolve_called_function(inst)
            .is_some_and(|callee| function_has_enum_attribute(callee, "returns_twice"))
}

/// deopt 返回值是否只被紧邻的 `ret` 使用（精确豁免条件：不逃逸、不跨块）。
fn deopt_result_only_feeds_next_ret(inst: InstructionValue<'_>) -> bool {
    let next = unsafe { LLVMGetNextInstruction(inst.as_value_ref()) };
    if next.is_null() || unsafe { LLVMGetInstructionOpcode(next) } != LLVMOpcode::LLVMRet {
        return false;
    }
    let mut use_ref = unsafe { LLVMGetFirstUse(inst.as_value_ref()) };
    while !use_ref.is_null() {
        if unsafe { LLVMGetUser(use_ref) } != next {
            return false;
        }
        use_ref = unsafe { LLVMGetNextUse(use_ref) };
    }
    true
}

/// musttail / 精确豁免的 deopt 调用之后必须仍然紧邻 ret（fix_stack 可能插入 reload）。
fn special_calls_keep_ret_adjacency(func: FunctionValue<'_>) -> bool {
    for bb in func.get_basic_blocks() {
        for inst in bb.get_instructions() {
            let opcode = unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) };
            if opcode != LLVMOpcode::LLVMCall {
                continue;
            }
            let is_musttail = unsafe { LLVMGetTailCallKind(inst.as_value_ref()) }
                == LLVMTailCallKind::LLVMTailCallKindMustTail;
            let is_deopt = called_function_name(inst)
                .is_some_and(|name| name.starts_with("llvm.experimental.deoptimize"));
            if !is_musttail && !is_deopt {
                continue;
            }
            let next = unsafe { LLVMGetNextInstruction(inst.as_value_ref()) };
            if next.is_null() || unsafe { LLVMGetInstructionOpcode(next) } != LLVMOpcode::LLVMRet {
                return false;
            }
        }
    }
    true
}

/// 校验模块内已存在的 CFF helper 是否与预期 ABI 一致：函数类型、C 调用约定，
/// 且参数/返回值不带 `byval` / `sret` / `inalloca` 等 ABI 属性（普通优化属性不影响调用）。
fn helper_abi_compatible(module: &Module<'_>, family: CffRngFamily) -> bool {
    /// 会改变调用 ABI 的参数/返回属性。
    const ABI_ATTRS: &[&str] = &[
        "byval",
        "byref",
        "sret",
        "inalloca",
        "preallocated",
        "inreg",
        "nest",
        "swiftself",
        "swiftasync",
        "alignstack",
        "returned",
    ];
    let symbols = family.symbols();
    let ctx = module.get_context();
    let ptr_ty = ctx.ptr_type(AddressSpace::default());
    let i64_ty = ctx.i64_type();
    let i32_ty = ctx.i32_type();
    let init_ty = ctx
        .void_type()
        .fn_type(&[ptr_ty.into(), i64_ty.into(), i64_ty.into()], false);
    let next_ty = i32_ty.fn_type(&[ptr_ty.into()], false);
    let check = |func: FunctionValue<'_>, expected: llvm_pass::inkwell::types::FunctionType<'_>| {
        if func.get_type() != expected || func.get_call_conventions() != 0 {
            return false;
        }
        let abi_attr_set = |loc: AttributeLoc| {
            ABI_ATTRS.iter().any(|&name| {
                let kind = Attribute::get_named_enum_kind_id(name);
                kind != 0 && func.get_enum_attribute(loc, kind).is_some()
            })
        };
        if abi_attr_set(AttributeLoc::Return) {
            return false;
        }
        (0..func.count_params()).all(|idx| !abi_attr_set(AttributeLoc::Param(idx)))
    };
    let init_ok = module
        .get_function(symbols.init)
        .is_some_and(|func| check(func, init_ty));
    let peek_ok = module
        .get_function(symbols.peek)
        .is_some_and(|func| check(func, next_ty));
    let consume_ok = module
        .get_function(symbols.consume)
        .is_some_and(|func| check(func, next_ty));
    init_ok && peek_ok && consume_ok
}

/// 从入口块出发的可达块集合（键为块指针）。
fn reachable_blocks(func: FunctionValue<'_>) -> FxHashSet<usize> {
    let mut reachable: FxHashSet<usize> = FxHashSet::default();
    let Some(entry) = func.get_first_basic_block() else {
        return reachable;
    };
    let mut stack = vec![entry];
    while let Some(bb) = stack.pop() {
        if !reachable.insert(bb.as_mut_ptr() as usize) {
            continue;
        }
        if let Some(term) = bb.get_terminator() {
            for idx in 0..term.num_successors() {
                if let Some(succ) = term.get_successor(idx)
                    && !reachable.contains(&(succ.as_mut_ptr() as usize))
                {
                    stack.push(succ);
                }
            }
        }
    }
    reachable
}

/// 常量树（含嵌套 `ConstantExpr` / 聚合）中是否含指向 `target` 的 `blockaddress`。
fn constant_tree_has_block_address(value: LLVMValueRef, target: LLVMValueRef, depth: u32) -> bool {
    if value.is_null() || depth > 32 {
        return false;
    }
    // LLVM 23 的 BlockAddress 不再把 Function 作为操作数持有，只能遍历常量树识别。
    if unsafe { LLVMGetValueKind(value) } == LLVMValueKind::LLVMBlockAddressValueKind {
        return unsafe { LLVMGetBlockAddressFunction(value) } == target;
    }
    if unsafe { LLVMIsAConstant(value) }.is_null() {
        return false;
    }
    let count = unsafe { LLVMGetNumOperands(value) };
    (0..count).any(|idx| {
        constant_tree_has_block_address(
            unsafe { LLVMGetOperand(value, idx as u32) },
            target,
            depth + 1,
        )
    })
}

/// 模块中是否有 `blockaddress` 取用了本函数的块地址（取用时不可删除不可达块）。
fn block_address_taken(module: &Module<'_>, func: FunctionValue<'_>) -> bool {
    let target = func.as_value_ref();
    for global in module.get_globals() {
        if let Some(init) = global.get_initializer()
            && constant_tree_has_block_address(init.as_value_ref(), target, 0)
        {
            return true;
        }
    }
    for function in module.get_functions() {
        for bb in function.get_basic_blocks() {
            for inst in bb.get_instructions() {
                let count = unsafe { LLVMGetNumOperands(inst.as_value_ref()) };
                for idx in 0..count {
                    if constant_tree_has_block_address(
                        unsafe { LLVMGetOperand(inst.as_value_ref(), idx as u32) },
                        target,
                        0,
                    ) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// 从 `phi` 中删除前驱属于 `dead` 的入边；有变化时重建 PHI。
fn drop_phi_incoming_from(
    builder: &Builder<'_>,
    phi: InstructionValue<'_>,
    dead: &FxHashSet<usize>,
) {
    let raw = phi.as_value_ref();
    let count = unsafe { LLVMCountIncoming(raw) };
    let mut values = Vec::with_capacity(count as usize);
    let mut blocks = Vec::with_capacity(count as usize);
    for idx in 0..count {
        let block = unsafe { LLVMGetIncomingBlock(phi.as_value_ref(), idx) };
        if dead.contains(&(block as usize)) {
            continue;
        }
        values.push(unsafe { LLVMGetIncomingValue(raw, idx) });
        blocks.push(block);
    }
    if values.len() as u32 == count {
        return;
    }
    debug_assert!(
        !values.is_empty(),
        "可达块的 PHI 至少保留一个来自可达前驱的入边"
    );
    if values.is_empty() {
        return;
    }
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

/// 删除不可达基本块，返回删除数量；块地址被取用或死块含 EH 指令时返回 `None`。
///
/// 先断开不可达块内部的值依赖（PHI 删除、其余结果 RAUW 为 poison、终结符改
/// `unreachable`），再重建可达块 PHI，最后删除，避免删除顺序造成悬挂引用。
fn remove_unreachable_blocks(
    builder: &Builder<'_>,
    module: &Module<'_>,
    func: FunctionValue<'_>,
) -> Option<usize> {
    let reachable = reachable_blocks(func);
    let dead: Vec<BasicBlock<'_>> = func
        .get_basic_blocks()
        .into_iter()
        .filter(|bb| !reachable.contains(&(bb.as_mut_ptr() as usize)))
        .collect();
    if dead.is_empty() {
        return Some(0);
    }
    if block_address_taken(module, func) {
        return None;
    }
    for bb in &dead {
        for inst in bb.get_instructions() {
            let opcode = unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) };
            if matches!(
                opcode,
                LLVMOpcode::LLVMInvoke
                    | LLVMOpcode::LLVMCatchSwitch
                    | LLVMOpcode::LLVMCatchPad
                    | LLVMOpcode::LLVMCleanupPad
                    | LLVMOpcode::LLVMCatchRet
                    | LLVMOpcode::LLVMCleanupRet
                    | LLVMOpcode::LLVMResume
                    | LLVMOpcode::LLVMLandingPad
            ) {
                return None;
            }
        }
    }

    let dead_keys: FxHashSet<usize> = dead.iter().map(|bb| bb.as_mut_ptr() as usize).collect();
    for &bb in &dead {
        let mut phis = Vec::new();
        for inst in bb.get_instructions() {
            if unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) } == LLVMOpcode::LLVMPHI {
                phis.push(inst);
                continue;
            }
            let ty = unsafe { LLVMTypeOf(inst.as_value_ref()) };
            if unsafe { LLVMGetTypeKind(ty) } == LLVMTypeKind::LLVMVoidTypeKind {
                continue;
            }
            // SAFETY: ty 是存活指令的结果类型；poison 是该类型的合法值。
            unsafe {
                let poison = LLVMGetPoison(ty);
                LLVMReplaceAllUsesWith(inst.as_value_ref(), poison);
            }
        }
        for phi in phis {
            // SAFETY: phi 是存活 PHI；poison 是其结果类型的合法值。
            unsafe {
                let poison = LLVMGetPoison(LLVMTypeOf(phi.as_value_ref()));
                LLVMReplaceAllUsesWith(phi.as_value_ref(), poison);
            }
            phi.erase_from_basic_block();
        }
    }
    for &bb in &dead {
        if let Some(term) = bb.get_terminator() {
            term.erase_from_basic_block();
            builder.position_at_end(bb);
            let _ = builder.build_unreachable();
        }
    }
    for bb in func.get_basic_blocks() {
        if dead_keys.contains(&(bb.as_mut_ptr() as usize)) {
            continue;
        }
        let phis: Vec<InstructionValue<'_>> = bb
            .get_instructions()
            .take_while(|inst| {
                (unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) }) == LLVMOpcode::LLVMPHI
            })
            .collect();
        for phi in phis {
            drop_phi_incoming_from(builder, phi, &dead_keys);
        }
    }
    let count = dead.len();
    for bb in dead {
        // SAFETY: 已断开全部值与块引用，bb 无使用者。
        unsafe { LLVMDeleteBasicBlock(bb.as_mut_ptr()) };
    }
    Some(count)
}

/// alloca 指针是否被要求“操作数直接指向 alloca”的结构约束 intrinsic 使用。
fn alloca_has_structural_users(inst: InstructionValue<'_>) -> bool {
    let mut use_ref = unsafe { LLVMGetFirstUse(inst.as_value_ref()) };
    while !use_ref.is_null() {
        let user = unsafe { LLVMGetUser(use_ref) };
        let inst_user = unsafe { LLVMIsAInstruction(user) };
        if !inst_user.is_null()
            && unsafe { LLVMGetInstructionOpcode(inst_user) } == LLVMOpcode::LLVMCall
        {
            let user_inst = unsafe { InstructionValue::new(inst_user) };
            if let Some(name) = called_function_name(user_inst)
                && (name.starts_with("llvm.lifetime.")
                    || name.starts_with("llvm.gcroot")
                    || name.starts_with("llvm.stackprotector")
                    || name.starts_with("llvm.localescape")
                    || name.starts_with("llvm.localrecover")
                    || name.starts_with("llvm.invariant."))
            {
                return true;
            }
        }
        use_ref = unsafe { LLVMGetNextUse(use_ref) };
    }
    false
}

/// C API 未暴露 `AllocaInst::isUsedWithInAlloca`，只能检查打印文本中的关键字。
fn alloca_is_inalloca(inst: InstructionValue<'_>) -> bool {
    let msg = unsafe { LLVMPrintValueToString(inst.as_value_ref()) };
    if msg.is_null() {
        return true;
    }
    let text = unsafe { std::ffi::CStr::from_ptr(msg) }
        .to_string_lossy()
        .into_owned();
    unsafe { LLVMDisposeMessage(msg) };
    text.contains("inalloca")
}

/// 入口块切分点：保证全部 alloca（含动态大小与 inalloca）留在入口块。
fn entry_split_point(entry: BasicBlock<'_>) -> Option<InstructionValue<'_>> {
    let mut seen_alloca = false;
    let mut after_last_alloca: Option<InstructionValue<'_>> = None;
    for inst in entry.get_instructions() {
        if unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) } == LLVMOpcode::LLVMAlloca {
            seen_alloca = true;
            after_last_alloca = None;
        } else if seen_alloca && after_last_alloca.is_none() {
            after_last_alloca = Some(inst);
        }
    }
    if seen_alloca {
        after_last_alloca.or_else(|| entry.get_terminator())
    } else {
        entry.first_non_phi_or_dbg_or_alloca()
    }
}

/// 终结符/指令形态门控：不满足平坦化前提的整函数跳过。
/// 返回 `(是否跳过, 是否已修改函数)`。
fn should_skip_shape(
    tag: &str,
    module: &ModuleRef<'_>,
    func: FunctionValue<'_>,
    name: &str,
    cfg: &ControlFlowFlatteningConfig,
) -> (bool, bool) {
    if name.starts_with("_llvm_cff_") {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: CFF PRNG helper 自身不参与平坦化",
            name
        );
        return (true, false);
    }
    if function_has_enum_attribute(func, "naked")
        || function_has_enum_attribute(func, "returns_twice")
    {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: 含 naked/returns_twice 属性",
            name
        );
        return (true, false);
    }
    if function_has_enum_attribute(func, "presplitcoroutine") {
        pdebug!(tag, module, "函数 {} 跳过: 含 presplitcoroutine 属性", name);
        return (true, false);
    }
    if name == "rust_eh_personality" {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: EH personality 例程不参与平坦化",
            name
        );
        return (true, false);
    }
    let inkwell_module = module.as_inkwell();
    let builder = inkwell_module.get_context().create_builder();
    let mut modified = false;
    match remove_unreachable_blocks(&builder, &inkwell_module, func) {
        Some(0) => {}
        Some(count) => {
            pdebug!(
                tag,
                module,
                "函数 {} 先删除 {} 个不可达基本块再平坦化",
                name,
                count
            );
            modified = true;
        }
        None => {
            pdebug!(
                tag,
                module,
                "函数 {} 跳过: 存在不可达基本块且无法安全删除（blockaddress 或含 EH 指令）",
                name
            );
            return (true, false);
        }
    }
    let block_count = func.count_basic_blocks() as usize;
    if block_count < 2 {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: 只有 1 个基本块, 无需平坦化",
            name
        );
        return (true, false);
    }
    if cfg.skip_total_blocks != 0 && block_count > cfg.skip_total_blocks {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: 基本块数 {} 超过平坦化上限 {}",
            name,
            block_count,
            cfg.skip_total_blocks
        );
        return (true, false);
    }
    let entry_block = func.get_first_basic_block();
    let mut total_switch_cases = 0usize;

    for bb in func.get_basic_blocks() {
        let is_entry = Some(bb) == entry_block;
        for inst in bb.get_instructions() {
            let opcode = unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) };
            if opcode == LLVMOpcode::LLVMAlloca {
                // 切分点保证全部 alloca 留在入口块；只有 inalloca 的栈布局约束
                // 不允许入口块再被改写。
                if is_entry && !inst.is_static_alloca() && alloca_is_inalloca(inst) {
                    pdebug!(tag, module, "函数 {} 跳过: 入口块含 inalloca", name);
                    return (true, false);
                }
                // 非 entry 块 alloca 的指针若逃出块且被结构约束 intrinsic 使用，
                // fix_stack 的栈槽降级会破坏“操作数必须直接指向 alloca”。
                if !is_entry {
                    let escapes = value_escapes(inst, bb) || inst.is_used_outside_of_block(bb);
                    if escapes && alloca_has_structural_users(inst) {
                        pdebug!(
                            tag,
                            module,
                            "函数 {} 跳过: 非 entry 块 {} 的 alloca 逃逸且被结构约束 intrinsic 使用",
                            name,
                            bb.get_name().to_string_lossy()
                        );
                        return (true, false);
                    }
                }
            }
            if inst.is_token_type()
                || matches!(
                    opcode,
                    LLVMOpcode::LLVMCatchPad
                        | LLVMOpcode::LLVMCleanupPad
                        | LLVMOpcode::LLVMLandingPad
                )
            {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 含 token/EH pad 类型指令, 暂不支持异常路径",
                    name
                );
                return (true, false);
            }
            let demotable = opcode == LLVMOpcode::LLVMPHI
                || value_escapes(inst, bb)
                || inst.is_used_outside_of_block(bb);
            if demotable && !instruction_result_type_supports_stack_slot(inst) {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 基本块 {} 含不支持栈槽降级的指令结果类型",
                    name,
                    bb.get_name().to_string_lossy()
                );
                return (true, false);
            }
            if opcode == LLVMOpcode::LLVMCall {
                if call_is_returns_twice(inst) {
                    pdebug!(tag, module, "函数 {} 跳过: 含 returns_twice 调用点", name);
                    return (true, false);
                }
                let deopt_exempt = called_function_name(inst)
                    .is_some_and(|name| name.starts_with("llvm.experimental.deoptimize"))
                    && deopt_result_only_feeds_next_ret(inst);
                if let Some(callee_name) = called_function_name(inst)
                    && (callee_name.starts_with("llvm.localescape")
                        || callee_name.starts_with("llvm.localrecover")
                        || callee_name.starts_with("llvm.coro.")
                        || callee_name.starts_with("llvm.eh.sjlj.")
                        || (callee_name.starts_with("llvm.experimental.deoptimize")
                            && !deopt_exempt))
                {
                    pdebug!(
                        tag,
                        module,
                        "函数 {} 跳过: 含入口/协程/去优化敏感 intrinsic {}",
                        name,
                        callee_name
                    );
                    return (true, false);
                }
            }
            if matches!(
                opcode,
                LLVMOpcode::LLVMInvoke
                    | LLVMOpcode::LLVMCatchSwitch
                    | LLVMOpcode::LLVMCleanupRet
                    | LLVMOpcode::LLVMCatchRet
                    | LLVMOpcode::LLVMIndirectBr
                    | LLVMOpcode::LLVMCallBr
                    | LLVMOpcode::LLVMResume
            ) {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 基本块 {} 含不支持的终结/异常指令",
                    name,
                    bb.get_name().to_string_lossy()
                );
                return (true, false);
            }
        }

        let Some(term) = bb.get_terminator() else {
            pdebug!(
                tag,
                module,
                "函数 {} 跳过: 基本块 {} 缺少终结指令",
                name,
                bb.get_name().to_string_lossy()
            );
            return (true, false);
        };
        if !unsafe { LLVMIsASwitchInst(term.as_value_ref()) }.is_null() {
            let cases = term.switch_num_cases() as usize;
            total_switch_cases = total_switch_cases.saturating_add(cases);
            if cfg.max_total_switch_cases != 0 && total_switch_cases > cfg.max_total_switch_cases {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: switch case 总数 {} 超过函数级上限 {}",
                    name,
                    total_switch_cases,
                    cfg.max_total_switch_cases
                );
                return (true, false);
            }
            if cfg.max_native_switch_cases == 0 || cases > cfg.max_native_switch_cases {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 原生 switch case 数 {} 超过上限 {}（0 表示禁止 switch）",
                    name,
                    cases,
                    cfg.max_native_switch_cases
                );
                return (true, false);
            }
            if extract_condition(term).is_none()
                || term.switch_default_dest().is_none()
                || (0..term.switch_num_cases()).any(|idx| term.switch_get_case(idx).is_none())
            {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 基本块 {} 的 switch 形态无法安全改写",
                    name,
                    bb.get_name().to_string_lossy()
                );
                return (true, false);
            }
        } else if is_branch_inst(term) {
            let num_succ = term.num_successors();
            let invalid_branch = !matches!(num_succ, 1 | 2)
                || (0..num_succ).any(|idx| term.get_successor(idx).is_none())
                || (num_succ == 2 && extract_condition(term).is_none());
            if invalid_branch {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 基本块 {} 的分支形态无法安全改写",
                    name,
                    bb.get_name().to_string_lossy()
                );
                return (true, false);
            }
        } else if term.num_successors() > 0 {
            pdebug!(
                tag,
                module,
                "函数 {} 跳过: 基本块 {} 含未知带后继终结指令",
                name,
                bb.get_name().to_string_lossy()
            );
            return (true, false);
        }
    }

    // 入口块不能有前驱；不可达块内的 SSA 使用不受常规支配约束，平坦化后会变成
    // 可达并触发 verifier 错误（如非 PHI 自引用/前向引用），必须整函数跳过。
    let Some(entry_block) = entry_block else {
        pdebug!(tag, module, "函数 {} 跳过: 函数没有入口块", name);
        return (true, false);
    };
    let mut reachable: FxHashSet<usize> = FxHashSet::default();
    let mut stack = vec![entry_block];
    let mut entry_has_predecessor = false;
    while let Some(bb) = stack.pop() {
        if !reachable.insert(bb.as_mut_ptr() as usize) {
            continue;
        }
        let Some(term) = bb.get_terminator() else {
            continue;
        };
        for idx in 0..term.num_successors() {
            let Some(target) = term.get_successor(idx) else {
                continue;
            };
            if target == entry_block {
                entry_has_predecessor = true;
            }
            if !reachable.contains(&(target.as_mut_ptr() as usize)) {
                stack.push(target);
            }
        }
    }
    if entry_has_predecessor {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: 基本块存在指向入口块的后继",
            name
        );
        return (true, false);
    }
    (false, modified)
}

/// 跨 LLVM 21~23 判定分支指令：`LLVMIsABranchInst` 均可用，LLVM 23 仅产生 deprecated 警告。
#[allow(deprecated)]
fn is_branch_inst(term: InstructionValue<'_>) -> bool {
    !unsafe { LLVMIsABranchInst(term.as_value_ref()) }.is_null()
}

fn position_at_first_insertion<'ctx>(builder: &Builder<'ctx>, bb: BasicBlock<'ctx>) {
    if let Some(pt) = bb.first_insertion_pt() {
        builder.position_before(&pt);
    } else if let Some(term) = bb.get_terminator() {
        builder.position_before(&term);
    } else {
        builder.position_at_end(bb);
    }
}

fn next_case_value<'ctx>(i32_ty: IntType<'ctx>, used: &mut BTreeSet<u32>) -> IntValue<'ctx> {
    loop {
        let value = random::<u32>();
        if value != 0 && used.insert(value) {
            return i32_ty.const_int(u64::from(value), false);
        }
    }
}

fn build_helper_call<'ctx>(
    builder: &Builder<'ctx>,
    callee: FunctionValue<'ctx>,
    state_ptr: PointerValue<'ctx>,
    name: &str,
) -> IntValue<'ctx> {
    let args = [state_ptr.as_basic_value_enum().into()];
    let call = builder
        .build_call(callee, &args, name)
        .expect("build cff helper call");
    call.try_as_basic_value().unwrap_basic().into_int_value()
}

fn build_init_call<'ctx>(
    builder: &Builder<'ctx>,
    callee: FunctionValue<'ctx>,
    state_ptr: PointerValue<'ctx>,
    i64_ty: IntType<'ctx>,
    seed: u128,
) {
    let lo = i64_ty.const_int(seed as u64, false);
    let hi = i64_ty.const_int((seed >> 64) as u64, false);
    let args = [
        state_ptr.as_basic_value_enum().into(),
        lo.as_basic_value_enum().into(),
        hi.as_basic_value_enum().into(),
    ];
    let _ = builder
        .build_call(callee, &args, "")
        .expect("build cff helper init call");
}

fn load_switch_state<'ctx>(
    builder: &Builder<'ctx>,
    i32_ty: IntType<'ctx>,
    sw_ptr: PointerValue<'ctx>,
    name: &str,
) -> IntValue<'ctx> {
    let loaded = builder
        .build_load(i32_ty, sw_ptr, name)
        .expect("build cff switch load")
        .into_int_value();
    // SAFETY: loaded 是刚生成的存活 i32 load 指令。
    unsafe {
        LLVMSetVolatile(loaded.as_value_ref(), 1);
    }
    loaded
}

fn store_switch_state<'ctx>(
    builder: &Builder<'ctx>,
    sw_ptr: PointerValue<'ctx>,
    value: IntValue<'ctx>,
) {
    let store = builder
        .build_store(sw_ptr, value)
        .expect("build cff switch store");
    let _ = store.set_volatile(true);
}

fn extract_condition(term: InstructionValue) -> Option<IntValue> {
    match term.get_operand(0)? {
        Operand::Value(BasicValueEnum::IntValue(cond)) => Some(cond),
        _ => None,
    }
}

fn flatten_function<'ctx>(
    tag: &str,
    module: &ModuleRef<'_>,
    ctx: ContextRef<'ctx>,
    func: FunctionValue<'ctx>,
    cfg: &ControlFlowFlatteningConfig,
    blocks: usize,
    helpers: HelperFns<'ctx>,
) -> (bool, bool) {
    let func_name = func.get_name().to_string_lossy().into_owned();
    let i32_ty = ctx.i32_type();
    let i64_ty = ctx.i64_type();

    let suffix = format!("_{:016x}", random::<u64>());

    let Some(entry) = func.get_first_basic_block() else {
        return (false, false);
    };
    if entry_split_point(entry).is_none() {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: 入口块没有可切分的指令",
            func_name
        );
        return (false, false);
    }

    hoist_static_allocas(func);
    // 跨块使用的 PHI 结果经 DemotePHIToStack 后会产生新 reload，需要第二轮降级；
    // 配置已归一为 >= 2，这里兜底防止未经 `finalize()` 的配置或直接构造的规则覆盖低于有效下限。
    let max_fix_stack_iters = cfg.max_fix_stack_iters.max(2);
    if !fix_stack(func, max_fix_stack_iters) {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: fixStack 超过 {} 轮未收敛",
            func_name,
            max_fix_stack_iters
        );
        return (true, false);
    }
    hoist_static_allocas(func);
    if !special_calls_keep_ret_adjacency(func) {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: fixStack 后 musttail/deopt 调用不再紧邻 ret",
            func_name
        );
        return (true, false);
    }

    let Some(split_pt) = entry_split_point(entry) else {
        return (true, false);
    };
    let bb_end_of_entry = entry.split_at(split_pt, &format!("cff.first{suffix}"));
    let mut orig_bb: Vec<BasicBlock<'ctx>> = vec![bb_end_of_entry];
    for bb in func.get_basic_blocks() {
        if bb != entry && bb != bb_end_of_entry {
            orig_bb.push(bb);
        }
    }
    if orig_bb.len() <= 1 {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: 拆分入口块后已无可平坦化的其余块",
            func_name
        );
        return (true, false);
    }

    // Fisher-Yates 打乱原基本块顺序，供状态机布局与 case 值分配使用。
    for i in (1..orig_bb.len()).rev() {
        let j = random_range(0..=i);
        orig_bb.swap(i, j);
    }

    let mut used_cases = BTreeSet::new();
    // 只读查询表：按块句柄映射 case 值，仅用于查找，不迭代，保持确定性；
    // 原块顺序仍由 orig_bb 保留供布局与 switch case 构造使用。
    let mut case_lookup: FxHashMap<usize, IntValue<'ctx>> = FxHashMap::default();
    for &bb in &orig_bb {
        let value = next_case_value(i32_ty, &mut used_cases);
        case_lookup.insert(bb.as_mut_ptr() as usize, value);
    }
    let case_for_block =
        |bb: BasicBlock<'ctx>| case_lookup.get(&(bb.as_mut_ptr() as usize)).copied();
    let entry_case =
        case_for_block(bb_end_of_entry).expect("entry split block must have a case value");

    let builder = ctx.create_builder();
    let loop_end = ctx.append_basic_block(func, &format!("cff.loopEnd{suffix}"));
    let loop_entry = ctx.append_basic_block(func, &format!("cff.loopEntry{suffix}"));
    let _ = loop_entry.move_after(entry);

    position_at_first_insertion(&builder, entry);
    let state_ty = ctx.i8_type().array_type(STATE_SLOT_SIZE);
    let state_ptr = builder
        .build_alloca(state_ty, &format!("cff.rng{suffix}"))
        .expect("build cff state alloca");
    // SAFETY: state_ptr 是刚生成的存活 alloca 指令。
    unsafe {
        LLVMSetAlignment(state_ptr.as_value_ref(), STATE_SLOT_ALIGN);
    }
    let sw_ptr = builder
        .build_alloca(i32_ty, &format!("cff.swVar{suffix}"))
        .expect("build cff switch alloca");
    // SAFETY: sw_ptr 是刚生成的存活 alloca 指令。
    unsafe {
        LLVMSetAlignment(sw_ptr.as_value_ref(), 4);
    }
    build_init_call(&builder, helpers.init, state_ptr, i64_ty, random::<u128>());
    let entry_key = build_helper_call(&builder, helpers.peek, state_ptr, "cff.initKey");
    let init_cipher = builder
        .build_xor(entry_case, entry_key, &format!("cff.encInit{suffix}"))
        .expect("build cff init cipher");
    store_switch_state(&builder, sw_ptr, init_cipher);

    builder.position_at_end(loop_entry);
    let cipher_at_entry =
        load_switch_state(&builder, i32_ty, sw_ptr, &format!("cff.cipher{suffix}"));
    let decoded_key = build_helper_call(&builder, helpers.consume, state_ptr, "cff.decodeKey");
    let switch_cond = builder
        .build_xor(
            cipher_at_entry,
            decoded_key,
            &format!("cff.switchCond{suffix}"),
        )
        .expect("build cff switch cond");
    let mut orig_cases: Vec<(IntValue<'ctx>, BasicBlock<'ctx>)> = Vec::with_capacity(orig_bb.len());
    for &bb in &orig_bb {
        let case_val = case_for_block(bb).expect("orig block must have a case value");
        orig_cases.push((case_val, bb));
    }
    let switch_inst = builder
        .build_switch(switch_cond, loop_end, &orig_cases)
        .expect("build cff dispatch switch");

    builder.position_at_end(loop_end);
    let _ = builder.build_unconditional_branch(loop_entry);

    for &bb in &orig_bb {
        let _ = bb.move_before(loop_end);
    }

    // 所有诱饵值共用一个 trap 块：trap 用 peek 预置 entryCase 密文，使下一轮分发回到入口。
    let decoy_count = decoy_case_count(blocks, cfg.decoy_cases_pct);
    if decoy_count > 0 {
        let trap = ctx.append_basic_block(func, &format!("cff.decoyTrap{suffix}"));
        let _ = trap.move_before(loop_end);
        builder.position_at_end(trap);
        let trap_key = build_helper_call(&builder, helpers.peek, state_ptr, "cff.trapKey");
        let trap_cipher = builder
            .build_xor(entry_case, trap_key, &format!("cff.trapCipher{suffix}"))
            .expect("build cff trap cipher");
        store_switch_state(&builder, sw_ptr, trap_cipher);
        let _ = builder.build_unconditional_branch(loop_end);
        for _ in 0..decoy_count {
            let decoy_val = next_case_value(i32_ty, &mut used_cases);
            switch_inst.switch_add_case(decoy_val, trap);
        }
    }

    if let Some(term) = entry.get_terminator() {
        term.erase_from_basic_block();
    }
    builder.position_at_end(entry);
    let _ = builder.build_unconditional_branch(loop_entry);

    for &bb in &orig_bb {
        let Some(term) = bb.get_terminator() else {
            pwarn!(
                tag,
                module,
                "函数 {} 的基本块 {} 缺少终结指令，中止平坦化",
                func_name,
                bb.get_name().to_string_lossy()
            );
            return (true, false);
        };
        let is_switch = !unsafe { LLVMIsASwitchInst(term.as_value_ref()) }.is_null();
        let is_branch = is_branch_inst(term);
        let next_case: IntValue<'ctx> = if is_switch {
            let Some(cond) = extract_condition(term) else {
                pwarn!(
                    tag,
                    module,
                    "函数 {} 的 switch 缺少条件操作数，中止平坦化",
                    func_name
                );
                return (true, false);
            };
            let Some(default_dest) = term.switch_default_dest() else {
                pwarn!(
                    tag,
                    module,
                    "函数 {} 的 switch 缺少默认目标，中止平坦化",
                    func_name
                );
                return (true, false);
            };
            let Some(default_case) = case_for_block(default_dest) else {
                pwarn!(
                    tag,
                    module,
                    "函数 {} 的 switch 默认目标不在可平坦化集合中，中止平坦化",
                    func_name
                );
                return (true, false);
            };
            let mut resolved = Vec::with_capacity(term.switch_num_cases() as usize);
            for idx in 0..term.switch_num_cases() {
                let Some((case_val, dest)) = term.switch_get_case(idx) else {
                    pwarn!(
                        tag,
                        module,
                        "函数 {} 的 switch case 读取失败，中止平坦化",
                        func_name
                    );
                    return (true, false);
                };
                let Some(dest_case) = case_for_block(dest) else {
                    pwarn!(
                        tag,
                        module,
                        "函数 {} 的 switch case 目标不在可平坦化集合中，中止平坦化",
                        func_name
                    );
                    return (true, false);
                };
                resolved.push((case_val, dest_case));
            }
            term.erase_from_basic_block();
            builder.position_at_end(bb);
            let mut next_case = default_case;
            for (case_val, dest_case) in resolved {
                let cmp = builder
                    .build_int_compare(
                        llvm_pass::inkwell::IntPredicate::EQ,
                        cond,
                        case_val,
                        &format!("cff.sw.cmp{suffix}"),
                    )
                    .expect("build cff switch cmp");
                let selected = builder
                    .build_select(cmp, dest_case, next_case, &format!("cff.sw.next{suffix}"))
                    .expect("build cff switch select")
                    .into_int_value();
                next_case = selected;
            }
            next_case
        } else if is_branch {
            let num_succ = term.num_successors();
            if num_succ == 1 {
                let Some(succ) = term.get_successor(0) else {
                    pwarn!(
                        tag,
                        module,
                        "函数 {} 的无条件分支缺少后继，中止平坦化",
                        func_name
                    );
                    return (true, false);
                };
                let Some(case_val) = case_for_block(succ) else {
                    pwarn!(
                        tag,
                        module,
                        "函数 {} 的分支目标不在可平坦化集合中，中止平坦化",
                        func_name
                    );
                    return (true, false);
                };
                term.erase_from_basic_block();
                builder.position_at_end(bb);
                case_val
            } else if num_succ == 2 {
                let Some(cond) = extract_condition(term) else {
                    pwarn!(
                        tag,
                        module,
                        "函数 {} 的条件分支缺少条件操作数，中止平坦化",
                        func_name
                    );
                    return (true, false);
                };
                let (Some(succ_true), Some(succ_false)) =
                    (term.get_successor(0), term.get_successor(1))
                else {
                    pwarn!(
                        tag,
                        module,
                        "函数 {} 的条件分支缺少后继，中止平坦化",
                        func_name
                    );
                    return (true, false);
                };
                let (Some(case_true), Some(case_false)) =
                    (case_for_block(succ_true), case_for_block(succ_false))
                else {
                    pwarn!(
                        tag,
                        module,
                        "函数 {} 的条件分支目标不在可平坦化集合中，中止平坦化",
                        func_name
                    );
                    return (true, false);
                };
                term.erase_from_basic_block();
                builder.position_at_end(bb);
                builder
                    .build_select(
                        cond,
                        case_true,
                        case_false,
                        &format!("cff.nextCase{suffix}"),
                    )
                    .expect("build cff branch select")
                    .into_int_value()
            } else {
                pwarn!(
                    tag,
                    module,
                    "函数 {} 的分支后继数量异常，中止平坦化",
                    func_name
                );
                return (true, false);
            }
        } else if term.num_successors() > 0 {
            pwarn!(
                tag,
                module,
                "函数 {} 存在未知带后继终结指令，中止平坦化",
                func_name
            );
            return (true, false);
        } else {
            // ret / unreachable 等无后继终结符保持原样。
            continue;
        };
        let next_key = build_helper_call(&builder, helpers.peek, state_ptr, "cff.nextKey");
        let next_cipher = builder
            .build_xor(next_case, next_key, &format!("cff.nextCipher{suffix}"))
            .expect("build cff next cipher");
        store_switch_state(&builder, sw_ptr, next_cipher);
        let _ = builder.build_unconditional_branch(loop_end);
    }

    (true, true)
}

pub struct ControlFlowFlatteningPass;

impl ModulePass for ControlFlowFlatteningPass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.control_flow_flattening;
        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        let inkwell_module = module.as_inkwell();
        let mut planned: Vec<PlannedFunction> = Vec::new();
        let mut skipped = 0usize;
        let mut any_modified_pre = false;
        for func in inkwell_module.get_functions() {
            let func_name = func.get_name().to_string_lossy().into_owned();
            if func.as_global_value().is_declaration() {
                pdebug!(tag, module, "函数 {} 跳过: 只有声明, 没有函数体", func_name);
                skipped += 1;
                continue;
            }
            if func.count_basic_blocks() == 0 {
                pdebug!(tag, module, "函数 {} 跳过: 没有任何基本块", func_name);
                skipped += 1;
                continue;
            }
            let decision = CONFIG
                .target_func
                .decide_symbol(&FuncSymbol::new(&func_name), RULE_NAME);
            let (effective_cfg, force) = match decision {
                TargetDecision::Skip => {
                    skipped += 1;
                    continue;
                }
                TargetDecision::Explicit { config } => {
                    let resolved = config
                        .and_then(PassRule::as_control_flow_flattening)
                        .map_or_else(|| cfg.clone(), |rule| rule.resolve(cfg));
                    (resolved, true)
                }
                TargetDecision::Abstain => (cfg.clone(), false),
            };
            let (skip_shape, shape_modified) =
                should_skip_shape(tag, module, func, &func_name, &effective_cfg);
            any_modified_pre |= shape_modified;
            if skip_shape {
                skipped += 1;
                continue;
            }
            if !force && random_range(1..=100u8) > effective_cfg.other_pct {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 未命中随机混淆, 概率 {}%",
                    func_name,
                    effective_cfg.other_pct
                );
                skipped += 1;
                continue;
            }
            let blocks = func.count_basic_blocks() as usize;
            let family = select_family(&effective_cfg);
            planned.push(PlannedFunction {
                func_name,
                family,
                cfg: effective_cfg,
                blocks,
            });
        }

        if planned.is_empty() {
            pdebug!(tag, module, "当前模块没有可平坦化的函数。");
            return PreservedAnalyses::All;
        }

        let mut needed: Vec<CffRngFamily> = Vec::new();
        for family in CffRngFamily::ALL {
            if planned.iter().any(|p| p.family == family) {
                needed.push(family);
            }
        }

        // 准备每个生成器族的 helper：完整且 ABI 兼容的定义直接复用；定义不完整或
        // ABI 不匹配时改用唯一 internal 名字重新链接，只让该族失效而不放弃整个模块。
        let mut helper_map: Vec<(CffRngFamily, HelperFns<'_>)> = Vec::with_capacity(needed.len());
        let mut linked_any = false;
        for &family in &needed {
            let symbols = family.symbols();
            let defined_count = [symbols.init, symbols.peek, symbols.consume]
                .into_iter()
                .filter(|symbol| {
                    inkwell_module
                        .get_function(symbol)
                        .is_some_and(|func| func.count_basic_blocks() > 0)
                })
                .count();
            if defined_count == 3 && helper_abi_compatible(&inkwell_module, family) {
                let (Some(init), Some(peek), Some(consume)) = (
                    inkwell_module.get_function(symbols.init),
                    inkwell_module.get_function(symbols.peek),
                    inkwell_module.get_function(symbols.consume),
                ) else {
                    pwarn!(
                        tag,
                        module,
                        "模块已有的 CFF 生成器 {} helper 定义不可用，改用新副本",
                        family.display_name()
                    );
                    continue;
                };
                helper_map.push((
                    family,
                    HelperFns {
                        init,
                        peek,
                        consume,
                    },
                ));
                continue;
            }

            let suffix = (defined_count != 0).then(|| format!("_{:016x}", random::<u64>()));
            let names = [symbols.init, symbols.peek, symbols.consume].map(|name| {
                suffix
                    .as_ref()
                    .map_or_else(|| name.to_owned(), |s| format!("{name}{s}"))
            });
            if suffix.is_some() {
                pwarn!(
                    tag,
                    module,
                    "模块已存在不可用（不完整或 ABI 不匹配）的 CFF 生成器 {} helper 定义，改用唯一 internal 副本",
                    family.display_name()
                );
            }
            let mut ir = match cff_helper_ir(family) {
                Ok(ir) => ir,
                Err(err) => {
                    perror!(
                        tag,
                        module,
                        "编译 CFF 生成器 {} helper 失败: {}",
                        family.display_name(),
                        err
                    );
                    continue;
                }
            };
            if suffix.is_some() {
                ir = ir
                    .replace(symbols.init, &names[0])
                    .replace(symbols.peek, &names[1])
                    .replace(symbols.consume, &names[2]);
            }
            if let Err(err) = link_ir_to_module(&inkwell_module, ir, LinkOptions::INTERNALIZE) {
                perror!(
                    tag,
                    module,
                    "链接 CFF 生成器 {} helper 失败: {}",
                    family.display_name(),
                    err
                );
                continue;
            }
            linked_any = true;
            let (Some(init), Some(peek), Some(consume)) = (
                inkwell_module.get_function(&names[0]),
                inkwell_module.get_function(&names[1]),
                inkwell_module.get_function(&names[2]),
            ) else {
                perror!(
                    tag,
                    module,
                    "链接后的模块缺少 CFF 生成器 {} helper 符号",
                    family.display_name()
                );
                continue;
            };
            helper_map.push((
                family,
                HelperFns {
                    init,
                    peek,
                    consume,
                },
            ));
        }

        let mut flattened = 0usize;
        let mut any_modified = linked_any || any_modified_pre;
        for planned_fn in &planned {
            let Some(func) = inkwell_module.get_function(&planned_fn.func_name) else {
                continue;
            };
            let Some((_, helpers)) = helper_map
                .iter()
                .find(|(family, _)| *family == planned_fn.family)
            else {
                continue;
            };
            let (modified, flattened_ok) = flatten_function(
                tag,
                module,
                inkwell_module.get_context(),
                func,
                &planned_fn.cfg,
                planned_fn.blocks,
                *helpers,
            );
            any_modified |= modified;
            if flattened_ok {
                flattened += 1;
                pinfo!(
                    tag,
                    module,
                    "平坦化 {} ({} 个块, 使用方案 {})",
                    planned_fn.func_name,
                    planned_fn.blocks,
                    planned_fn.family.display_name()
                );
            } else {
                skipped += 1;
            }
        }

        pinfo!(
            tag,
            module,
            "ControlFlowFlattening 完成: 平坦化 {} 个函数, 跳过 {} 个函数",
            flattened,
            skipped
        );

        if any_modified {
            PreservedAnalyses::None
        } else {
            PreservedAnalyses::All
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_family_follows_configured_dispatch() {
        for (dispatch, expected) in [
            (CffDispatch::SplitMix64, CffRngFamily::SplitMix64),
            (CffDispatch::Xoshiro, CffRngFamily::Xoshiro),
            (CffDispatch::Cwg, CffRngFamily::Cwg),
        ] {
            let cfg = ControlFlowFlatteningConfig {
                dispatch,
                ..Default::default()
            };
            assert_eq!(select_family(&cfg), expected);
        }
    }

    #[test]
    fn decoy_case_count_uses_block_percentage_ceiling() {
        assert_eq!(decoy_case_count(0, 50), 0);
        assert_eq!(decoy_case_count(3, 0), 0);
        assert_eq!(decoy_case_count(1, 1), 1);
        assert_eq!(decoy_case_count(10, 10), 1);
        assert_eq!(decoy_case_count(11, 10), 2);
        assert_eq!(decoy_case_count(4, 50), 2);
        assert_eq!(decoy_case_count(5, 100), 5);
    }
}
