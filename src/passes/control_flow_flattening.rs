// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/control_flow_flattening.rs

//! PRNG 控制流平坦化：把函数切分为状态机分发器，switch 条件由函数外
//! `lib-unknown-rand` helper 推进栈上 PRNG 状态生成；不迁移 XorDelta 编码器。

use std::collections::BTreeSet;

use lib_unknown::rand::core::{random, random_range};
use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::builder::Builder;
use llvm_pass::inkwell::context::ContextRef;
use llvm_pass::inkwell::types::IntType;
use llvm_pass::inkwell::values::{
    AsValueRef, BasicValue, BasicValueEnum, FunctionValue, InstructionValue, IntValue, Operand,
    PointerValue,
};
#[allow(deprecated)] // LLVM 23 将旧分支判定 C API 标记为 deprecated，但 21/22 仍需使用。
use llvm_pass::llvm_sys::core::LLVMIsABranchInst;
use llvm_pass::llvm_sys::core::{
    LLVMGetFirstUse, LLVMGetInstructionOpcode, LLVMGetInstructionParent, LLVMGetNextUse,
    LLVMGetTailCallKind, LLVMGetUser, LLVMIsAInstruction, LLVMIsASwitchInst, LLVMSetAlignment,
    LLVMSetVolatile,
};
use llvm_pass::llvm_sys::{LLVMOpcode, LLVMTailCallKind};
use llvm_pass::{BasicBlockExt, InstructionExt, ModulePass, ModuleRef, PreservedAnalyses};

use crate::utils::conf::CONFIG;
use crate::utils::conf::control_flow_flattening::ControlFlowFlatteningConfig;
use crate::utils::conf::target_func::{FuncSymbol, PassRule, TargetDecision};
use crate::utils::ir_utils::{CffRngFamily, LinkOptions, cff_helper_ir, link_ir_to_module};
use crate::*;

pub const PASS_NAME: &str = "ControlFlowFlattening";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "control_flow_flattening";
/// 目标函数入口栈上 PRNG 状态槽大小与对齐（覆盖全部 helper 的 `CffState`）。
const STATE_SLOT_SIZE: u32 = 256;
const STATE_SLOT_ALIGN: u32 = 16;
/// 与旧 PCG32 编码器一致的块数门槛，低于该值不启用 Cwg64。
const CWG_MIN_BLOCKS: usize = 15;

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

/// 选择 PRNG 生成器族：Cwg64 仅在块数达到门槛时可用；总权重为 0 时均匀兜底。
fn select_family(cfg: &ControlFlowFlatteningConfig, blocks: usize) -> CffRngFamily {
    let mut available: Vec<(CffRngFamily, u32)> = Vec::with_capacity(3);
    for family in CffRngFamily::ALL {
        let weight = match family {
            CffRngFamily::SplitMix64 => cfg.splitmix64_weight,
            CffRngFamily::Xoshiro => cfg.xoshiro_weight,
            CffRngFamily::Cwg if blocks >= CWG_MIN_BLOCKS => cfg.cwg_weight,
            CffRngFamily::Cwg => continue,
        };
        available.push((family, weight));
    }
    let total: u32 = available.iter().map(|(_, w)| *w).sum();
    if total == 0 {
        return available[random_range(0..available.len())].0;
    }
    let mut roll = random_range(0..total);
    for (family, weight) in &available {
        if roll < *weight {
            return *family;
        }
        roll -= *weight;
    }
    available
        .last()
        .map_or(CffRngFamily::SplitMix64, |(f, _)| *f)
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

/// 将所有静态 alloca 提升到入口块头部，避免后续被留在状态机分歧块中。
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

/// 把 PHI 与跨块使用的指令降级到栈槽，直到函数内部不再存在跨块 SSA 依赖。
fn fix_stack(func: FunctionValue<'_>, max_iters: usize) -> bool {
    let Some(entry) = func.get_first_basic_block() else {
        return false;
    };
    let mut iters = 0usize;
    loop {
        iters += 1;
        if iters > max_iters {
            return false;
        }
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
        if regs.is_empty() && phis.is_empty() {
            return true;
        }
        let insert_pt = entry.first_insertion_pt();
        for inst in regs {
            // SAFETY: inst 来自存活基本块的非终结指令；insert_pt 属于入口块或为空。
            let _ = unsafe { inst.demote_reg_to_stack(false, insert_pt) };
        }
        for phi in phis {
            // SAFETY: phi 已由 opcode 确认是 PHINode。
            let _ = unsafe { phi.demote_phi_to_stack(insert_pt) };
        }
    }
}

fn function_has_enum_attribute(func: FunctionValue<'_>, name: &str) -> bool {
    let kind = Attribute::get_named_enum_kind_id(name);
    func.get_enum_attribute(AttributeLoc::Function, kind)
        .is_some()
}

/// 终结符/指令形态门控：不满足平坦化前提的整函数跳过。
fn should_skip_shape(
    tag: &str,
    module: &ModuleRef<'_>,
    func: FunctionValue<'_>,
    name: &str,
    cfg: &ControlFlowFlatteningConfig,
) -> bool {
    if name.starts_with("_llvm_cff_") {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: CFF PRNG helper 自身不参与平坦化",
            name
        );
        return true;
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
        return true;
    }
    let block_count = func.count_basic_blocks() as usize;
    if block_count < 2 {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: 只有 1 个基本块, 无需平坦化",
            name
        );
        return true;
    }
    if block_count > cfg.max_flatten_blocks {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: 基本块数 {} 超过平坦化上限 {}",
            name,
            block_count,
            cfg.max_flatten_blocks
        );
        return true;
    }

    for bb in func.get_basic_blocks() {
        for inst in bb.get_instructions() {
            let opcode = unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) };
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
                return true;
            }
            if opcode == LLVMOpcode::LLVMCall
                && unsafe { LLVMGetTailCallKind(inst.as_value_ref()) }
                    == LLVMTailCallKind::LLVMTailCallKindMustTail
            {
                pdebug!(tag, module, "函数 {} 跳过: 含 musttail 调用", name);
                return true;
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
                return true;
            }
        }

        let Some(term) = bb.get_terminator() else {
            continue;
        };
        if !unsafe { LLVMIsASwitchInst(term.as_value_ref()) }.is_null() {
            let cases = term.switch_num_cases() as usize;
            if cases > cfg.max_native_switch_cases {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 原生 switch case 数 {} 超过上限 {}",
                    name,
                    cases,
                    cfg.max_native_switch_cases
                );
                return true;
            }
        } else if !is_branch_inst(term) && term.num_successors() > 0 {
            pdebug!(
                tag,
                module,
                "函数 {} 跳过: 基本块 {} 含未知带后继终结指令",
                name,
                bb.get_name().to_string_lossy()
            );
            return true;
        }
    }
    false
}

/// 跨 LLVM 21~23 判定分支指令；LLVM 23 仅将旧 C API 标为 deprecated，函数仍可用。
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

fn extract_condition<'ctx>(term: InstructionValue<'ctx>) -> Option<IntValue<'ctx>> {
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
    family: CffRngFamily,
    helpers: HelperFns<'ctx>,
) -> (bool, bool) {
    let func_name = func.get_name().to_string_lossy().into_owned();
    let i32_ty = ctx.i32_type();
    let i64_ty = ctx.i64_type();

    let suffix = format!("_{:016x}", random::<u64>());

    hoist_static_allocas(func);
    if !fix_stack(func, cfg.max_fix_stack_iters) {
        pdebug!(
            tag,
            module,
            "函数 {} 跳过: fixStack 超过 {} 轮未收敛",
            func_name,
            cfg.max_fix_stack_iters
        );
        return (true, false);
    }
    hoist_static_allocas(func);

    let Some(entry) = func.get_first_basic_block() else {
        return (true, false);
    };
    let Some(split_pt) = entry.first_non_phi_or_dbg_or_alloca() else {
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

    let orig_set = orig_bb.clone();
    for &bb in &orig_bb {
        let Some(term) = bb.get_terminator() else {
            continue;
        };
        let num_succ = term.num_successors();
        for idx in 0..num_succ {
            let Some(succ) = term.get_successor(idx) else {
                continue;
            };
            if !orig_set.contains(&succ) {
                pdebug!(
                    tag,
                    module,
                    "函数 {} 跳过: 基本块存在指向入口/外部块的后继",
                    func_name
                );
                return (true, false);
            }
        }
    }

    // Fisher-Yates 打乱原基本块顺序，供状态机布局与 case 值分配使用。
    for i in (1..orig_bb.len()).rev() {
        let j = random_range(0..=i);
        orig_bb.swap(i, j);
    }

    let mut used_cases = BTreeSet::new();
    let mut case_map: Vec<(BasicBlock<'ctx>, IntValue<'ctx>)> = Vec::with_capacity(orig_bb.len());
    for &bb in &orig_bb {
        let value = next_case_value(i32_ty, &mut used_cases);
        case_map.push((bb, value));
    }
    let entry_case = case_map
        .iter()
        .find(|(bb, _)| *bb == bb_end_of_entry)
        .map(|(_, value)| *value)
        .expect("entry split block must have a case value");

    let builder = ctx.create_builder();
    let loop_end = ctx.append_basic_block(func, &format!("cff.loopEnd{suffix}"));
    let loop_entry = ctx.append_basic_block(func, &format!("cff.loopEntry{suffix}"));
    let _ = loop_entry.move_after(entry);

    // 入口块初始化：栈上 opaque PRNG 状态槽 + switch 密文槽 + helper init + 初始 cipher。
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

    // 循环入口解码与 switch 分发器。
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
        let Some(case_val) = case_map
            .iter()
            .find(|(candidate, _)| *candidate == bb)
            .map(|(_, value)| *value)
        else {
            continue;
        };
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

    // 诱饵 case：所有诱饵值指向同一个 trap 块，trap 用 peek 预置 entryCase 的密文。
    let extra_decoy = match family {
        CffRngFamily::SplitMix64 => random_range(0..4usize),
        CffRngFamily::Xoshiro | CffRngFamily::Cwg => random_range(0..3usize),
    };
    let decoy_count = cfg.decoy_cases.saturating_add(extra_decoy);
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

    // 入口块末尾改为无条件跳入分发循环。
    if let Some(term) = entry.get_terminator() {
        term.erase_from_basic_block();
    }
    builder.position_at_end(entry);
    let _ = builder.build_unconditional_branch(loop_entry);

    // 改写每个原基本块的终结指令为“写入下一状态密文 + 跳回 loopEnd”。
    for &bb in &orig_bb {
        let Some(term) = bb.get_terminator() else {
            continue;
        };
        let is_switch = !unsafe { LLVMIsASwitchInst(term.as_value_ref()) }.is_null();
        let is_branch = is_branch_inst(term);
        if is_switch {
            let Some(cond) = extract_condition(term) else {
                pwarn!(
                    tag,
                    module,
                    "函数 {} 的 switch 缺少条件操作数，跳过该块",
                    func_name
                );
                continue;
            };
            let Some(default_dest) = term.switch_default_dest() else {
                continue;
            };
            let Some(mut next_case) = case_map
                .iter()
                .find(|(candidate, _)| *candidate == default_dest)
                .map(|(_, value)| *value)
            else {
                continue;
            };
            let mut cases = Vec::with_capacity(term.switch_num_cases() as usize);
            for idx in 0..term.switch_num_cases() {
                if let Some(pair) = term.switch_get_case(idx) {
                    cases.push(pair);
                }
            }
            term.erase_from_basic_block();
            builder.position_at_end(bb);
            for (case_val, dest) in cases {
                let Some(dest_case) = case_map
                    .iter()
                    .find(|(candidate, _)| *candidate == dest)
                    .map(|(_, value)| *value)
                else {
                    continue;
                };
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
            let next_key = build_helper_call(&builder, helpers.peek, state_ptr, "cff.nextKey");
            let next_cipher = builder
                .build_xor(next_case, next_key, &format!("cff.nextCipher{suffix}"))
                .expect("build cff next cipher");
            store_switch_state(&builder, sw_ptr, next_cipher);
            let _ = builder.build_unconditional_branch(loop_end);
        } else if is_branch {
            let num_succ = term.num_successors();
            if num_succ == 0 {
                continue;
            }
            let next_case = if num_succ == 1 {
                let Some(succ) = term.get_successor(0) else {
                    continue;
                };
                let Some(case_val) = case_map
                    .iter()
                    .find(|(candidate, _)| *candidate == succ)
                    .map(|(_, value)| *value)
                else {
                    continue;
                };
                term.erase_from_basic_block();
                builder.position_at_end(bb);
                case_val
            } else {
                let Some(cond) = extract_condition(term) else {
                    continue;
                };
                let (Some(succ_true), Some(succ_false)) =
                    (term.get_successor(0), term.get_successor(1))
                else {
                    continue;
                };
                let (Some(case_true), Some(case_false)) = (
                    case_map
                        .iter()
                        .find(|(candidate, _)| *candidate == succ_true)
                        .map(|(_, value)| *value),
                    case_map
                        .iter()
                        .find(|(candidate, _)| *candidate == succ_false)
                        .map(|(_, value)| *value),
                ) else {
                    continue;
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
            };
            let next_key = build_helper_call(&builder, helpers.peek, state_ptr, "cff.nextKey");
            let next_cipher = builder
                .build_xor(next_case, next_key, &format!("cff.nextCipher{suffix}"))
                .expect("build cff next cipher");
            store_switch_state(&builder, sw_ptr, next_cipher);
            let _ = builder.build_unconditional_branch(loop_end);
        } else if term.num_successors() > 0 {
            pwarn!(
                tag,
                module,
                "函数 {} 存在未知带后继终结指令，保留原块 {}",
                func_name,
                bb.get_name().to_string_lossy()
            );
        }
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
            if should_skip_shape(tag, module, func, &func_name, &effective_cfg) {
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
            let family = select_family(&effective_cfg, blocks);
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

        let mut compiled_ir: Vec<(CffRngFamily, String)> = Vec::new();
        for &family in &needed {
            let symbols = family.symbols();
            let already_present = inkwell_module.get_function(symbols.init).is_some()
                && inkwell_module.get_function(symbols.peek).is_some()
                && inkwell_module.get_function(symbols.consume).is_some();
            if already_present {
                continue;
            }
            match cff_helper_ir(family) {
                Ok(ir) => compiled_ir.push((family, ir)),
                Err(err) => {
                    perror!(
                        tag,
                        module,
                        "编译 CFF 生成器 {} helper 失败: {}",
                        family.display_name(),
                        err
                    );
                    return PreservedAnalyses::All;
                }
            }
        }

        let mut linked_any = false;
        for (family, ir) in compiled_ir {
            if let Err(err) = link_ir_to_module(&inkwell_module, ir, LinkOptions::INTERNALIZE) {
                perror!(
                    tag,
                    module,
                    "链接 CFF 生成器 {} helper 失败: {}",
                    family.display_name(),
                    err
                );
                return if linked_any {
                    PreservedAnalyses::None
                } else {
                    PreservedAnalyses::All
                };
            }
            linked_any = true;
        }

        let mut helper_map: Vec<(CffRngFamily, HelperFns<'_>)> = Vec::with_capacity(needed.len());
        for &family in &needed {
            let symbols = family.symbols();
            let init = inkwell_module.get_function(symbols.init);
            let peek = inkwell_module.get_function(symbols.peek);
            let consume = inkwell_module.get_function(symbols.consume);
            let (Some(init), Some(peek), Some(consume)) = (init, peek, consume) else {
                perror!(
                    tag,
                    module,
                    "链接后的模块缺少 CFF 生成器 {} helper 符号",
                    family.display_name()
                );
                return PreservedAnalyses::None;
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
        let mut any_modified = linked_any;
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
                planned_fn.family,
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
    fn select_family_respects_zero_weight_and_block_gate() {
        let mut cfg = ControlFlowFlatteningConfig {
            splitmix64_weight: 0,
            xoshiro_weight: 0,
            cwg_weight: 100,
            ..Default::default()
        };
        for _ in 0..20 {
            assert_eq!(select_family(&cfg, 15), CffRngFamily::Cwg);
            assert!(matches!(
                select_family(&cfg, 14),
                CffRngFamily::SplitMix64 | CffRngFamily::Xoshiro
            ));
        }
        cfg.cwg_weight = 0;
        for _ in 0..20 {
            assert!(matches!(
                select_family(&cfg, 14),
                CffRngFamily::SplitMix64 | CffRngFamily::Xoshiro
            ));
        }
    }
}
