// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// src/all_pass/slice_obfuscation.rs

use std::ffi::{CStr, c_char, c_uint};

use llvm_pass::inkwell::module::Linkage;
use llvm_pass::inkwell::values::{
    ArrayValue, AsValueRef, BasicValue, BasicValueEnum, GlobalValue, InstructionValue,
};
use llvm_pass::llvm_sys::core::{
    LLVMBuildMemSet, LLVMConstInt, LLVMConstIntGetZExtValue, LLVMCountIncoming,
    LLVMCreateBuilderInContext, LLVMDeleteGlobal, LLVMDisposeBuilder, LLVMDisposeMessage,
    LLVMGetAggregateElement, LLVMGetAlignment, LLVMGetBasicBlockParent,
    LLVMGetCallSiteEnumAttribute, LLVMGetCalledValue, LLVMGetElementType, LLVMGetEntryBasicBlock,
    LLVMGetEnumAttributeAtIndex, LLVMGetEnumAttributeKindForName, LLVMGetFirstInstruction,
    LLVMGetFirstUse, LLVMGetIncomingValue, LLVMGetInstructionOpcode, LLVMGetInstructionParent,
    LLVMGetIntTypeWidth, LLVMGetModuleContext, LLVMGetNextInstruction, LLVMGetNumArgOperands,
    LLVMGetNumOperands, LLVMGetOperand, LLVMGetPointerAddressSpace, LLVMGetTypeKind,
    LLVMGetValueName2, LLVMInt8TypeInContext, LLVMIsAConstantDataArray, LLVMIsAConstantInt,
    LLVMIsAFunction, LLVMIsAInstruction, LLVMIsATerminatorInst, LLVMPositionBuilderBefore,
    LLVMPrintValueToString, LLVMSetAlignment, LLVMSetOperand, LLVMSetVolatile, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::{LLVMBasicBlockRef, LLVMContextRef, LLVMValueRef};
use llvm_pass::llvm_sys::{LLVMAttributeIndex, LLVMOpcode, LLVMTypeKind};
use llvm_pass::{ModulePass, ModuleRef, PreservedAnalyses};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::utils::conf::CONFIG;
use crate::utils::ir_rewrite::{
    FuncletCache, build_funclet_call, for_each_user, get_or_build_funclet_map,
    get_phi_incoming_terminator, is_non_insertable_eh_opcode, peel_constant_expr_users,
    replace_instruction_operand,
};
use crate::utils::{ir_link, rs2ir};
use crate::*;

const PASS_NAME: &str = "SliceObfuscation";
const MAX_GEP_ESCAPE_DEPTH: usize = 8;

struct Candidate<'ctx> {
    global: GlobalValue<'ctx>,
    name: String,
    /// 按机器端序展开的原始载荷字节
    bytes: Vec<u8>,
    /// 元素位宽（8 / 16 / 32 / 64 / 128）
    bit_width: u8,
    level: u8,
    align: u32,
    linkage: Linkage,
    /// true: `fn() -> *const T` (OnceLock 静态堆驻留)
    /// false: `fn(out_buf: *mut T, buf_len: usize) -> i32` (栈上临时缓冲区解密)
    lazy: bool,
    /// 是否通过了栈解密安全初筛（全部为直接指令引用、无指针逃逸、不在 WinEH 内且总字节数 <= stack_budget）
    stack_eligible: bool,
    /// 引用该常量的所有指令级 User（去重）
    inst_users: Vec<LLVMValueRef>,
}

/// 判断全局符号名是否为 `rs2ir` 生成的内部符号或 LLVM 内建符号
#[inline]
fn is_internal_or_generated_global(name: &str) -> bool {
    name.starts_with("llvm.")
        || name.starts_with("_llvm_resolve_")
        || name.starts_with("_llvm_bytes_")
        || name.starts_with("_llvm_words_")
        || name.starts_with("_llvm_dwords_")
        || name.starts_with("_llvm_qwords_")
        || name.starts_with("_llvm_dqwords_")
}

/// 解析 128-bit `ConstantInt`（兼容无符号十进制与补码负数字符串输出）
unsafe fn parse_const_i128(elem_val: LLVMValueRef) -> Option<u128> {
    unsafe {
        let msg_ptr = LLVMPrintValueToString(elem_val);
        if msg_ptr.is_null() {
            return None;
        }
        let parsed = CStr::from_ptr(msg_ptr)
            .to_str()
            .ok()
            .and_then(|s| s.split_whitespace().last())
            .and_then(|num_str| {
                if let Some(rest) = num_str.strip_prefix('-') {
                    rest.parse::<u128>().ok().map(|mag| 0u128.wrapping_sub(mag))
                } else {
                    num_str.parse::<u128>().ok()
                }
            });
        LLVMDisposeMessage(msg_ptr);
        parsed
    }
}

/// 从 `ConstantDataArray` 中提取元素位宽（8/16/32/64/128）与机器端序原始字节序列
fn extract_const_data_array(array: ArrayValue<'_>) -> Option<(Vec<u8>, u8)> {
    let array_ref = array.as_value_ref();
    if unsafe { LLVMIsAConstantDataArray(array_ref).is_null() } {
        return None;
    }

    let elem_ty = unsafe { LLVMGetElementType(LLVMTypeOf(array_ref)) };
    if elem_ty.is_null() || unsafe { LLVMGetTypeKind(elem_ty) } != LLVMTypeKind::LLVMIntegerTypeKind
    {
        return None;
    }

    let bit_width: u8 = match unsafe { LLVMGetIntTypeWidth(elem_ty) } {
        8 => 8,
        16 => 16,
        32 => 32,
        64 => 64,
        128 => 128,
        _ => return None,
    };

    if bit_width == 8
        && let Some(raw_bytes) = array.as_const_string()
    {
        return (!raw_bytes.is_empty()).then(|| (raw_bytes.to_vec(), 8));
    }

    let elem_count = array.get_type().len();
    if elem_count == 0 {
        return None;
    }

    let elem_bytes = usize::from(bit_width / 8);
    let mut raw_bytes = Vec::with_capacity(elem_count as usize * elem_bytes);

    unsafe {
        for idx in 0..elem_count {
            let elem_val = LLVMGetAggregateElement(array_ref, idx as c_uint);
            if elem_val.is_null() || LLVMIsAConstantInt(elem_val).is_null() {
                return None;
            }
            match bit_width {
                8 => raw_bytes
                    .extend_from_slice(&(LLVMConstIntGetZExtValue(elem_val) as u8).to_ne_bytes()),
                16 => raw_bytes
                    .extend_from_slice(&(LLVMConstIntGetZExtValue(elem_val) as u16).to_ne_bytes()),
                32 => raw_bytes
                    .extend_from_slice(&(LLVMConstIntGetZExtValue(elem_val) as u32).to_ne_bytes()),
                64 => {
                    raw_bytes.extend_from_slice(&LLVMConstIntGetZExtValue(elem_val).to_ne_bytes())
                }
                128 => raw_bytes.extend_from_slice(&parse_const_i128(elem_val)?.to_ne_bytes()),
                _ => return None,
            }
        }
    }

    Some((raw_bytes, bit_width))
}

/// 将机器端序字节切片按定宽块重组为对应元素向量
#[inline]
fn bytes_to_ne_vec<T, const N: usize>(bytes: &[u8], decode: fn([u8; N]) -> T) -> Vec<T> {
    bytes
        .chunks_exact(N)
        .map(|chunk| decode(chunk.try_into().unwrap()))
        .collect()
}

/// 按元素位宽分派调用对应宽度的 `rs2ir` 转换函数
fn generate_decrypt_fn(
    bytes: &[u8],
    bit_width: u8,
    level: u8,
    lazy: bool,
) -> (String, String, bool) {
    match bit_width {
        8 => rs2ir::slice2fn(bytes, level, lazy),
        16 => rs2ir::slice2fn(&bytes_to_ne_vec(bytes, u16::from_ne_bytes), level, lazy),
        32 => rs2ir::slice2fn(&bytes_to_ne_vec(bytes, u32::from_ne_bytes), level, lazy),
        64 => rs2ir::slice2fn(&bytes_to_ne_vec(bytes, u64::from_ne_bytes), level, lazy),
        128 => rs2ir::slice2fn(&bytes_to_ne_vec(bytes, u128::from_ne_bytes), level, lazy),
        _ => unreachable!("不支持的元素位宽: {bit_width}"),
    }
}

/// 收集全局常量的所有指令级 User（去重），并判断是否全部为直接指令引用
fn collect_instruction_users(global_ref: LLVMValueRef) -> (Vec<LLVMValueRef>, bool) {
    let mut inst_users = Vec::new();
    let mut seen_users = FxHashSet::default();
    let mut all_direct_inst = true;
    unsafe {
        for_each_user(global_ref, |user| {
            if !LLVMIsAInstruction(user).is_null() {
                if seen_users.insert(user as usize) {
                    inst_users.push(user);
                }
            } else {
                all_direct_inst = false;
            }
        });
    }
    (inst_users, all_direct_inst)
}

/// 计算常量及其直接/GEP 引用所需的最小内存对齐字节数（不低于元素自然字节对齐）
unsafe fn compute_required_alignment(
    global_ref: LLVMValueRef,
    bit_width: u8,
    inst_users: &[LLVMValueRef],
) -> u32 {
    let natural_align = u32::from(bit_width / 8).max(1);
    let mut max_align = unsafe { LLVMGetAlignment(global_ref) }.max(natural_align);
    unsafe {
        let mut worklist: Vec<(LLVMValueRef, usize)> = inst_users.iter().map(|&u| (u, 0)).collect();
        let mut visited = FxHashSet::default();
        while let Some((inst, depth)) = worklist.pop() {
            if !visited.insert(inst as usize) || depth > MAX_GEP_ESCAPE_DEPTH {
                continue;
            }
            match LLVMGetInstructionOpcode(inst) {
                LLVMOpcode::LLVMLoad | LLVMOpcode::LLVMStore => {
                    max_align = max_align.max(LLVMGetAlignment(inst));
                }
                LLVMOpcode::LLVMGetElementPtr => {
                    for_each_user(inst, |u| {
                        if !LLVMIsAInstruction(u).is_null() {
                            worklist.push((u, depth + 1));
                        }
                    });
                }
                _ => {}
            }
        }
    }
    max_align
}

/// 判断指令是否位于 MSVC WinEH funclet 内
unsafe fn instruction_in_funclet_region(
    inst: LLVMValueRef,
    funclet_cache: &mut FuncletCache,
) -> bool {
    unsafe {
        let block = LLVMGetInstructionParent(inst);
        if block.is_null() {
            return true;
        }
        let function = LLVMGetBasicBlockParent(block);
        if function.is_null() {
            return true;
        }
        let map = get_or_build_funclet_map(funclet_cache, function);
        map.contains_key(&block)
    }
}

/// 严格检查 LLVMCall 传参是否绝对不会造成栈指针逃逸（防止 Use-After-Return UB）
unsafe fn is_call_safe_for_stack_decryption(
    call_inst: LLVMValueRef,
    ptr_val: LLVMValueRef,
) -> bool {
    unsafe {
        let num_args = LLVMGetNumArgOperands(call_inst);
        if LLVMGetOperand(call_inst, num_args) == ptr_val {
            return false;
        }

        let ret_ty = LLVMTypeOf(call_inst);
        if !ret_ty.is_null()
            && !LLVMGetFirstUse(call_inst).is_null()
            && matches!(
                LLVMGetTypeKind(ret_ty),
                LLVMTypeKind::LLVMPointerTypeKind
                    | LLVMTypeKind::LLVMStructTypeKind
                    | LLVMTypeKind::LLVMArrayTypeKind
            )
        {
            return false;
        }

        let called_val = LLVMGetCalledValue(call_inst);
        let callee_fn = if !called_val.is_null() && !LLVMIsAFunction(called_val).is_null() {
            called_val
        } else {
            std::ptr::null_mut()
        };

        let is_readonly_mem_intrinsic = if !callee_fn.is_null() {
            let mut name_len = 0usize;
            let name_ptr = LLVMGetValueName2(callee_fn, &mut name_len);
            if !name_ptr.is_null() && name_len > 0 {
                let slice = std::slice::from_raw_parts(name_ptr as *const u8, name_len);
                slice.starts_with(b"llvm.memcpy.")
                    || slice.starts_with(b"llvm.memmove.")
                    || slice.starts_with(b"llvm.memcmp.")
            } else {
                false
            }
        } else {
            false
        };

        let nocapture_kind =
            LLVMGetEnumAttributeKindForName(b"nocapture".as_ptr() as *const c_char, 9);

        for arg_idx in 0..num_args {
            let arg = LLVMGetOperand(call_inst, arg_idx);
            if arg != ptr_val {
                continue;
            }
            if is_readonly_mem_intrinsic && arg_idx == 1 {
                continue;
            }
            if nocapture_kind == 0 {
                return false;
            }
            let attr_idx = (arg_idx + 1) as LLVMAttributeIndex;
            let has_callsite_nocapture =
                !LLVMGetCallSiteEnumAttribute(call_inst, attr_idx, nocapture_kind).is_null();
            let has_fn_nocapture = !callee_fn.is_null()
                && !LLVMGetEnumAttributeAtIndex(callee_fn, attr_idx, nocapture_kind).is_null();

            if !has_callsite_nocapture && !has_fn_nocapture {
                return false;
            }
        }
        true
    }
}

/// 判定单个指令级 User 是否满足非 Lazy（栈上分配 `alloca`）的安全条件
unsafe fn is_user_safe_for_stack_decryption(
    user: LLVMValueRef,
    ptr_val: LLVMValueRef,
    funclet_cache: &mut FuncletCache,
    visited: &mut FxHashSet<usize>,
    depth: usize,
) -> bool {
    if user.is_null() || depth > MAX_GEP_ESCAPE_DEPTH || !visited.insert(user as usize) {
        return false;
    }
    unsafe {
        let block = LLVMGetInstructionParent(user);
        if block.is_null() || LLVMGetBasicBlockParent(block).is_null() {
            return false;
        }
        let num_ops = LLVMGetNumOperands(user);
        for i in 0..num_ops {
            let op = LLVMGetOperand(user, i as c_uint);
            if !op.is_null() && LLVMGetTypeKind(LLVMTypeOf(op)) == LLVMTypeKind::LLVMTokenTypeKind {
                return false;
            }
        }
        if instruction_in_funclet_region(user, funclet_cache) {
            return false;
        }
        match LLVMGetInstructionOpcode(user) {
            LLVMOpcode::LLVMLoad | LLVMOpcode::LLVMICmp => true,
            LLVMOpcode::LLVMGetElementPtr => {
                let mut safe = true;
                for_each_user(user, |gep_user| {
                    if !safe
                        || LLVMIsAInstruction(gep_user).is_null()
                        || !is_user_safe_for_stack_decryption(
                            gep_user,
                            user,
                            funclet_cache,
                            visited,
                            depth + 1,
                        )
                    {
                        safe = false;
                    }
                });
                safe
            }
            LLVMOpcode::LLVMCall => is_call_safe_for_stack_decryption(user, ptr_val),
            LLVMOpcode::LLVMStore => LLVMGetOperand(user, 0) != ptr_val,
            _ => false,
        }
    }
}

/// 初筛该常量是否具备参与非 Lazy（栈缓冲区模式）预算分配的资格
fn is_eligible_for_stack_budget(
    bytes_len: usize,
    stack_budget: usize,
    all_direct_inst: bool,
    inst_users: &[LLVMValueRef],
    global_ref: LLVMValueRef,
    funclet_cache: &mut FuncletCache,
) -> bool {
    if !all_direct_inst || bytes_len == 0 || bytes_len > stack_budget || inst_users.is_empty() {
        return false;
    }
    let mut visited = FxHashSet::default();
    unsafe {
        inst_users.iter().all(|&u| {
            visited.clear();
            is_user_safe_for_stack_decryption(u, global_ref, funclet_cache, &mut visited, 0)
        })
    }
}

/// 在目标函数的 Entry Block 最顶部（跳过已有的 Alloca）定位 Builder，确保支配所有使用点
unsafe fn position_builder_at_entry_alloca(
    builder: &inkwell::builder::Builder,
    func_ref: LLVMValueRef,
) -> bool {
    unsafe {
        let entry_bb = LLVMGetEntryBasicBlock(func_ref);
        if entry_bb.is_null() {
            return false;
        }
        let mut inst = LLVMGetFirstInstruction(entry_bb);
        while !inst.is_null() && LLVMGetInstructionOpcode(inst) == LLVMOpcode::LLVMAlloca {
            inst = LLVMGetNextInstruction(inst);
        }
        if inst.is_null() {
            return false;
        }
        let target_inst = InstructionValue::new(inst);
        builder.position_before(&target_inst);
        true
    }
}

/// 在用户指令执行后立即用 volatile memset 擦除栈缓冲区明文（按总字节数 `byte_len_val_ref` 擦除）
unsafe fn wipe_stack_buffer_after_inst(
    ctx_ref: LLVMContextRef,
    after_inst: LLVMValueRef,
    stack_buf_ref: LLVMValueRef,
    byte_len_val_ref: LLVMValueRef,
    align: u32,
) {
    unsafe {
        if LLVMGetInstructionOpcode(after_inst) == LLVMOpcode::LLVMGetElementPtr
            || !LLVMIsATerminatorInst(after_inst).is_null()
        {
            return;
        }
        let next_inst = LLVMGetNextInstruction(after_inst);
        if next_inst.is_null() {
            return;
        }
        let raw_builder = LLVMCreateBuilderInContext(ctx_ref);
        if raw_builder.is_null() {
            return;
        }
        LLVMPositionBuilderBefore(raw_builder, next_inst);
        let i8_ty = LLVMInt8TypeInContext(ctx_ref);
        let zero_i8 = LLVMConstInt(i8_ty, 0, 0);
        let memset_inst = LLVMBuildMemSet(
            raw_builder,
            stack_buf_ref,
            zero_i8,
            byte_len_val_ref,
            align.max(1) as c_uint,
        );
        if !memset_inst.is_null() {
            LLVMSetVolatile(memset_inst, 1);
        }
        LLVMDisposeBuilder(raw_builder);
    }
}

pub struct SliceObfuscationPass;

impl ModulePass for SliceObfuscationPass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.slice_obfuscation;
        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        let stack_budget = cfg.stack_budget;
        let inkwell_module = module.as_inkwell();
        let context = inkwell_module.get_context();
        let ctx_ref = unsafe { LLVMGetModuleContext(inkwell_module.as_mut_ptr()) };

        // ==================== 阶段 0：预筛选多宽度常量数组并展开 ConstantExpr 遮蔽 ====================
        let mut raw_globals = Vec::new();
        for global in inkwell_module.get_globals() {
            if !global.is_constant() {
                continue;
            }
            let g_name_ref = global.get_name().to_str().unwrap_or("");
            if is_internal_or_generated_global(g_name_ref) {
                continue;
            }
            let global_ref = global.as_value_ref();
            unsafe {
                let g_ty = LLVMTypeOf(global_ref);
                if !g_ty.is_null()
                    && LLVMGetTypeKind(g_ty) == LLVMTypeKind::LLVMPointerTypeKind
                    && LLVMGetPointerAddressSpace(g_ty) != 0
                {
                    continue;
                }
            }
            let array = match global.get_initializer() {
                Some(BasicValueEnum::ArrayValue(arr)) => arr,
                Some(BasicValueEnum::StructValue(st)) if st.count_fields() == 1 => {
                    let Some(BasicValueEnum::ArrayValue(arr)) = st.get_field_at_index(0) else {
                        continue;
                    };
                    arr
                }
                _ => continue,
            };
            let Some((raw_bytes, bit_width)) = extract_const_data_array(array) else {
                continue;
            };
            if let Some(level) = cfg.decide_raw(&raw_bytes, bit_width, Some(module.name())) {
                raw_globals.push((global, g_name_ref.to_owned(), raw_bytes, bit_width, level));
            }
        }

        if raw_globals.is_empty() {
            pdebug!(tag, module, "当前模块没有需要混淆的常量数组。");
            return PreservedAnalyses::All;
        }

        for (global, _, _, _, _) in &raw_globals {
            unsafe {
                peel_constant_expr_users(ctx_ref, global.as_value_ref());
            }
        }

        // ==================== 阶段 1：Def-Use 收集、对齐分析与栈安全初筛 ====================
        let mut funclet_cache = FuncletCache::default();
        let mut candidates = Vec::with_capacity(raw_globals.len());

        for (global, name, bytes, bit_width, level) in raw_globals {
            let global_ref = global.as_value_ref();
            let (inst_users, all_direct_inst) = collect_instruction_users(global_ref);
            if inst_users.is_empty() {
                continue;
            }
            let align = unsafe { compute_required_alignment(global_ref, bit_width, &inst_users) };
            let stack_eligible = is_eligible_for_stack_budget(
                bytes.len(),
                stack_budget,
                all_direct_inst,
                &inst_users,
                global_ref,
                &mut funclet_cache,
            );
            candidates.push(Candidate {
                linkage: global.get_linkage(),
                global,
                name,
                bytes,
                bit_width,
                level,
                align,
                lazy: true,
                stack_eligible,
                inst_users,
            });
        }

        if candidates.is_empty() {
            pdebug!(tag, module, "当前模块没有存在指令级引用的常量数组。");
            return PreservedAnalyses::All;
        }

        // ==================== 阶段 2：按“价值密度”优先级贪心分配单函数栈预算（按总字节计） ====================
        let mut eligible_indices: Vec<usize> = (0..candidates.len())
            .filter(|&i| candidates[i].stack_eligible)
            .collect();
        eligible_indices.sort_by(|&a, &b| {
            let ca = &candidates[a];
            let cb = &candidates[b];
            cb.level
                .cmp(&ca.level)
                .then_with(|| ca.bytes.len().cmp(&cb.bytes.len()))
                .then_with(|| ca.inst_users.len().cmp(&cb.inst_users.len()))
        });

        let mut func_stack_used: FxHashMap<LLVMValueRef, usize> = FxHashMap::default();

        for idx in eligible_indices {
            let c = &mut candidates[idx];
            let bytes_len = c.bytes.len();

            let mut parent_fns: Vec<LLVMValueRef> = Vec::new();
            let mut valid = true;
            unsafe {
                for &user in &c.inst_users {
                    let bb = LLVMGetInstructionParent(user);
                    let func = if bb.is_null() {
                        std::ptr::null_mut()
                    } else {
                        LLVMGetBasicBlockParent(bb)
                    };
                    if func.is_null() {
                        valid = false;
                        break;
                    }
                    if !parent_fns.contains(&func) {
                        parent_fns.push(func);
                    }
                }
            }
            if !valid || parent_fns.is_empty() {
                continue;
            }

            let can_fit_all = parent_fns.iter().all(|&func| {
                let used = func_stack_used.get(&func).copied().unwrap_or(0);
                used.saturating_add(bytes_len) <= stack_budget
            });

            if can_fit_all {
                for func in parent_fns {
                    *func_stack_used.entry(func).or_insert(0) += bytes_len;
                }
                c.lazy = false;
            }
        }

        let non_lazy_count = candidates.iter().filter(|c| !c.lazy).count();
        pinfo!(
            tag,
            module,
            "发现 {} 个待混淆常量数组（其中 {} 个启用非 Lazy 栈解密，{} 个使用 Lazy 静态堆解密，单函数栈预算 = {} B），开始批量构建 IR...",
            candidates.len(),
            non_lazy_count,
            candidates.len() - non_lazy_count,
            stack_budget
        );

        // ==================== 阶段 3：批量合成并链接多宽度解密函数 IR ====================
        let mut fn_codes = Vec::with_capacity(candidates.len());
        let mut dedup_map: FxHashMap<(&[u8], u8, u8, bool), String> = FxHashMap::default();
        let mut target_fns = Vec::with_capacity(candidates.len());
        for c in &candidates {
            let key = (c.bytes.as_slice(), c.bit_width, c.level, c.lazy);
            let fn_name = if let Some(existing_fn) = dedup_map.get(&key) {
                existing_fn.clone()
            } else {
                let (code, name, _) = generate_decrypt_fn(&c.bytes, c.bit_width, c.level, c.lazy);
                fn_codes.push(code);
                dedup_map.insert(key, name.clone());
                name
            };
            target_fns.push(fn_name);
        }

        let ir_str = match rs2ir::to_ir(&fn_codes) {
            Ok(ir) => ir,
            Err(err) => {
                perror!(tag, module, "生成混淆 LLVM IR 失败: {}", err);
                return PreservedAnalyses::All;
            }
        };

        if let Err(err) = ir_link::link_ir_to_module(&inkwell_module, ir_str, true) {
            perror!(tag, module, "链接混淆 IR 到宿主模块失败: {}", err);
            return PreservedAnalyses::All;
        }

        // ==================== 阶段 4：注入解密调用并替换指令操作数 ====================
        let builder = context.create_builder();
        let mut replaced_globals = 0usize;
        let mut replaced_uses = 0usize;

        for (c, fn_name) in candidates.into_iter().zip(target_fns) {
            let Some(decrypt_fn) = inkwell_module.get_function(&fn_name) else {
                pwarn!(
                    tag,
                    module,
                    "未能在链接后的模块中找到解密函数 {} (对应常量 {})",
                    fn_name,
                    c.name
                );
                continue;
            };
            let global_ref: LLVMValueRef = c.global.as_value_ref();
            let decrypt_fn_ref: LLVMValueRef = decrypt_fn.as_value_ref();
            let elem_bytes = usize::from(c.bit_width / 8);

            if !c.lazy {
                // ==================== 分支 A：非 Lazy 模式（栈上 alloca 解密） ====================
                let elem_ty = match c.bit_width {
                    8 => context.i8_type(),
                    16 => context.i16_type(),
                    32 => context.i32_type(),
                    64 => context.i64_type(),
                    128 => context.i128_type(),
                    _ => continue,
                };
                let elem_count = c.bytes.len() / elem_bytes;
                let array_ty = elem_ty.array_type(elem_count as u32);

                let Some(usize_param) = decrypt_fn.get_nth_param(1) else {
                    continue;
                };
                let usize_ty = usize_param.get_type().into_int_type();
                let elem_count_val = usize_ty.const_int(elem_count as u64, false);
                let byte_len_val = usize_ty.const_int(c.bytes.len() as u64, false);
                let byte_len_val_ref = byte_len_val.as_value_ref();
                let required_align = c.align.max(elem_bytes as u32);

                let mut func_alloca_cache: FxHashMap<LLVMValueRef, BasicValueEnum<'_>> =
                    FxHashMap::default();

                for user in c.inst_users {
                    unsafe {
                        let parent_bb = LLVMGetInstructionParent(user);
                        if parent_bb.is_null() {
                            continue;
                        }
                        let parent_fn = LLVMGetBasicBlockParent(parent_bb);
                        if parent_fn.is_null() {
                            continue;
                        }
                        let stack_buf = if let Some(&cached_buf) = func_alloca_cache.get(&parent_fn)
                        {
                            cached_buf
                        } else {
                            if !position_builder_at_entry_alloca(&builder, parent_fn) {
                                continue;
                            }
                            let Ok(alloca_ptr) = builder.build_alloca(array_ty, "obf_stack_buf")
                            else {
                                continue;
                            };
                            if required_align > 1 {
                                LLVMSetAlignment(
                                    alloca_ptr.as_value_ref(),
                                    required_align as c_uint,
                                );
                            }
                            let buf_val = alloca_ptr.as_basic_value_enum();
                            func_alloca_cache.insert(parent_fn, buf_val);
                            buf_val
                        };

                        let inst = InstructionValue::new(user);
                        builder.position_before(&inst);
                        if builder
                            .build_call(decrypt_fn, &[stack_buf.into(), elem_count_val.into()], "")
                            .is_err()
                        {
                            pwarn!(tag, module, "构建非 Lazy 栈解密调用失败: {}", fn_name);
                            continue;
                        }

                        let stack_buf_ref = stack_buf.as_value_ref();
                        let count = replace_instruction_operand(user, global_ref, stack_buf_ref);
                        if count > 0 {
                            replaced_uses += count;
                            wipe_stack_buffer_after_inst(
                                ctx_ref,
                                user,
                                stack_buf_ref,
                                byte_len_val_ref,
                                required_align,
                            );
                        }
                    }
                }
            } else {
                // ==================== 分支 B：Lazy 回退模式（OnceLock 静态堆缓冲区） ====================
                let natural_align = (elem_bytes as u32).max(1);
                for user in c.inst_users {
                    unsafe {
                        let opcode = LLVMGetInstructionOpcode(user);
                        if opcode == LLVMOpcode::LLVMPHI {
                            let mut phi_bb_cache: FxHashMap<LLVMBasicBlockRef, LLVMValueRef> =
                                FxHashMap::default();
                            let incoming_count = LLVMCountIncoming(user);
                            for idx in 0..incoming_count {
                                if LLVMGetIncomingValue(user, idx) != global_ref {
                                    continue;
                                }
                                let Some((incoming_bb, terminator)) =
                                    get_phi_incoming_terminator(user, idx)
                                else {
                                    continue;
                                };
                                let call_val_ref =
                                    if let Some(&cached) = phi_bb_cache.get(&incoming_bb) {
                                        cached
                                    } else {
                                        let Some(call_ref) = build_funclet_call(
                                            ctx_ref,
                                            decrypt_fn_ref,
                                            terminator,
                                            incoming_bb,
                                            &mut funclet_cache,
                                            c"obf_arr",
                                        ) else {
                                            continue;
                                        };
                                        phi_bb_cache.insert(incoming_bb, call_ref);
                                        call_ref
                                    };
                                LLVMSetOperand(user, idx, call_val_ref);
                                replaced_uses += 1;
                            }
                        } else {
                            if is_non_insertable_eh_opcode(opcode) {
                                continue;
                            }
                            let parent_bb = LLVMGetInstructionParent(user);
                            if parent_bb.is_null() {
                                continue;
                            }
                            let Some(call_val_ref) = build_funclet_call(
                                ctx_ref,
                                decrypt_fn_ref,
                                user,
                                parent_bb,
                                &mut funclet_cache,
                                c"obf_arr",
                            ) else {
                                continue;
                            };

                            let count = replace_instruction_operand(user, global_ref, call_val_ref);
                            if count > 0 {
                                replaced_uses += count;
                                // HeapBuffer<T, N> 保证元素自然对齐 (bit_width / 8)，若原常量存在超对齐
                                // （如 SIMD align 16），将直接内存指令降级为元素自然对齐以避免硬件 SIGSEGV
                                if c.align > natural_align
                                    && matches!(
                                        opcode,
                                        LLVMOpcode::LLVMLoad | LLVMOpcode::LLVMStore
                                    )
                                {
                                    LLVMSetAlignment(user, natural_align as c_uint);
                                }
                            }
                        }
                    }
                }
            }

            // 仅当全局常量为模块局部符号且已无任何残留引用时，才彻底删除明文符号
            unsafe {
                if LLVMGetFirstUse(global_ref).is_null() {
                    if matches!(c.linkage, Linkage::Internal | Linkage::Private) {
                        LLVMDeleteGlobal(global_ref);
                        replaced_globals += 1;
                    } else {
                        pdebug!(
                            tag,
                            module,
                            "全局常量 {} 具有外部可见性 ({:?})，保留符号声明以防链接失败。",
                            c.name,
                            c.linkage
                        );
                    }
                } else {
                    pdebug!(
                        tag,
                        module,
                        "全局常量 {} 仍存在非指令级引用，保留原符号以保证 IR 合法。",
                        c.name
                    );
                }
            }
        }

        pinfo!(
            tag,
            module,
            "常量数组混淆完成：成功替换 {} 处指令引用，彻底抹除 {} 个明文全局常量。",
            replaced_uses,
            replaced_globals
        );
        PreservedAnalyses::None
    }
}
