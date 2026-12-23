// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/slice_obfuscation.rs

use std::ffi::{CStr, c_char, c_uint};

use llvm_pass::inkwell::module::Linkage;
use llvm_pass::inkwell::values::{
    ArrayValue, AsValueRef, BasicValue, BasicValueEnum, GlobalValue, InstructionValue,
};
use llvm_pass::llvm_sys::core::{
    LLVMAddAttributeAtIndex, LLVMAddCallSiteAttribute, LLVMBuildMemSet, LLVMConstBitCast,
    LLVMConstInt, LLVMConstIntGetZExtValue, LLVMCountBasicBlocks, LLVMCountIncoming,
    LLVMCreateBuilderInContext, LLVMCreateEnumAttribute, LLVMDeleteGlobal, LLVMDisposeBuilder,
    LLVMDisposeMessage, LLVMDisposeOperandBundle, LLVMGetAggregateElement, LLVMGetAlignment,
    LLVMGetAttributeCountAtIndex, LLVMGetAttributesAtIndex, LLVMGetBasicBlockParent,
    LLVMGetCallSiteAttributeCount, LLVMGetCallSiteAttributes, LLVMGetCallSiteEnumAttribute,
    LLVMGetCalledValue, LLVMGetConstOpcode, LLVMGetElementType, LLVMGetEntryBasicBlock,
    LLVMGetEnumAttributeAtIndex, LLVMGetEnumAttributeKind, LLVMGetEnumAttributeKindForName,
    LLVMGetEnumAttributeValue, LLVMGetFirstBasicBlock, LLVMGetFirstInstruction, LLVMGetFirstUse,
    LLVMGetIncomingValue, LLVMGetInstructionOpcode, LLVMGetInstructionParent, LLVMGetIntTypeWidth,
    LLVMGetModuleContext, LLVMGetNextBasicBlock, LLVMGetNextInstruction, LLVMGetNextUse,
    LLVMGetNumArgOperands, LLVMGetNumOperandBundleArgs, LLVMGetNumOperandBundles,
    LLVMGetNumOperands, LLVMGetOperand, LLVMGetOperandBundleArgAtIndex,
    LLVMGetOperandBundleAtIndex, LLVMGetPointerAddressSpace, LLVMGetPreviousInstruction,
    LLVMGetTailCallKind, LLVMGetTypeContext, LLVMGetTypeKind, LLVMGetUser, LLVMGetValueName2,
    LLVMInt1TypeInContext, LLVMInt8TypeInContext, LLVMIntTypeInContext, LLVMIsAConstant,
    LLVMIsAConstantArray, LLVMIsAConstantDataArray, LLVMIsAConstantExpr, LLVMIsAConstantFP,
    LLVMIsAConstantInt, LLVMIsAConstantStruct, LLVMIsAConstantVector, LLVMIsAFunction,
    LLVMIsAGlobalValue, LLVMIsAInstruction, LLVMIsATerminatorInst, LLVMIsAtomic,
    LLVMIsStringAttribute, LLVMPositionBuilderBefore, LLVMPrintValueToString,
    LLVMRemoveCallSiteEnumAttribute, LLVMRemoveEnumAttributeAtIndex, LLVMSetAlignment,
    LLVMSetOperand, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::{
    LLVMAttributeRef, LLVMBasicBlockRef, LLVMContextRef, LLVMTypeRef, LLVMValueRef,
};
use llvm_pass::llvm_sys::target::{
    LLVMGetModuleDataLayout, LLVMStoreSizeOfType, LLVMTargetDataRef,
};
use llvm_pass::llvm_sys::{LLVMAttributeIndex, LLVMOpcode, LLVMTailCallKind, LLVMTypeKind};
use llvm_pass::{ModulePass, ModuleRef, PreservedAnalyses};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::utils::conf::CONFIG;
use crate::utils::ir_utils::{
    FuncletCache, LinkOptions, RawBuilder, build_funclet_call, collect_const_expr_users,
    for_each_user, get_phi_incoming_terminator, is_non_insertable_eh_opcode, link_ir_to_module,
    materialize_const_expr_with_leaf, replace_instruction_operand, slice2fn, to_ir,
};
use crate::*;

const PASS_NAME: &str = "SliceObfuscation";
const MAX_GEP_ESCAPE_DEPTH: usize = 8;
/// 单条常量指针派生链的节点上限。超预算放弃该常量，而不是无限展开。
const ALIGN_DERIV_NODE_BUDGET: usize = 256;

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
    /// true: 静态堆驻留；false: 栈上临时缓冲区解密。
    lazy: bool,
    /// 是否通过栈解密安全初筛。
    stack_eligible: bool,
    /// 派生链上无法再降低的对齐下限。Lazy 缓冲区低于它时必须放弃该常量。
    preserve_align: u32,
    /// 去重后的指令级 User。
    inst_users: Vec<LLVMValueRef>,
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

/// 从常量数组（`ConstantDataArray` 或 `ConstantArray`）中提取元素位宽
/// （8/16/32/64/128）与机器端序原始字节序列。
///
/// LLVM 的 `ConstantDataSequential` 仅支持 ≤64 位整数元素，`[N x i128]` 以
/// `ConstantArray` 表示，因此必须同时接受两种数组常量。
fn extract_const_data_array(array: ArrayValue<'_>) -> Option<(Vec<u8>, u8)> {
    let array_ref = array.as_value_ref();
    let is_data_array = unsafe { !LLVMIsAConstantDataArray(array_ref).is_null() };
    let is_constant_array = unsafe { !LLVMIsAConstantArray(array_ref).is_null() };
    if !is_data_array && !is_constant_array {
        return None;
    }

    let elem_ty = unsafe { LLVMGetElementType(LLVMTypeOf(array_ref)) };
    if elem_ty.is_null() {
        return None;
    }
    let elem_kind = unsafe { LLVMGetTypeKind(elem_ty) };
    let is_fp = matches!(
        elem_kind,
        LLVMTypeKind::LLVMFloatTypeKind
            | LLVMTypeKind::LLVMHalfTypeKind
            | LLVMTypeKind::LLVMDoubleTypeKind
    );
    let bit_width: u8 = match elem_kind {
        LLVMTypeKind::LLVMIntegerTypeKind => match unsafe { LLVMGetIntTypeWidth(elem_ty) } {
            8 => 8,
            16 => 16,
            32 => 32,
            64 => 64,
            128 => 128,
            _ => return None,
        },
        // 浮点元素按其位模式视为同宽整数载荷；使用方按原类型读取，位模式不变。
        LLVMTypeKind::LLVMHalfTypeKind => 16,
        LLVMTypeKind::LLVMFloatTypeKind => 32,
        LLVMTypeKind::LLVMDoubleTypeKind => 64,
        _ => return None,
    };

    if bit_width == 8
        && is_data_array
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
            if elem_val.is_null() {
                return None;
            }
            // 浮点元素先按位转换为同宽整数，再走统一的位模式读取。
            let elem_val = if is_fp {
                if LLVMIsAConstantFP(elem_val).is_null() {
                    return None;
                }
                LLVMConstBitCast(
                    elem_val,
                    LLVMIntTypeInContext(LLVMGetTypeContext(elem_ty), u32::from(bit_width)),
                )
            } else if LLVMIsAConstantInt(elem_val).is_null() {
                return None;
            } else {
                elem_val
            };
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
        .as_chunks::<N>()
        .0
        .iter()
        .map(|chunk| decode(*chunk))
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
        8 => slice2fn(bytes, level, lazy),
        16 => slice2fn(&bytes_to_ne_vec(bytes, u16::from_ne_bytes), level, lazy),
        32 => slice2fn(&bytes_to_ne_vec(bytes, u32::from_ne_bytes), level, lazy),
        64 => slice2fn(&bytes_to_ne_vec(bytes, u64::from_ne_bytes), level, lazy),
        128 => slice2fn(&bytes_to_ne_vec(bytes, u128::from_ne_bytes), level, lazy),
        _ => unreachable!("不支持的元素位宽: {bit_width}"),
    }
}

/// 收集全局常量的所有指令级 User（含经 `ConstantExpr` 间接引用，去重），
/// 并判断是否全部为直接指令引用。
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
                // ConstantExpr 或其他常量用户视为非直接引用，保守禁止栈模式。
                all_direct_inst = false;
            }
        });
        for const_expr in collect_const_expr_users(global_ref) {
            for_each_user(const_expr, |user| {
                if !LLVMIsAInstruction(user).is_null() && seen_users.insert(user as usize) {
                    inst_users.push(user);
                }
            });
        }
    }
    (inst_users, all_direct_inst)
}

/// 将指令操作数中直接引用或经 `ConstantExpr` 间接引用的常量替换为运行期值。
/// `call_val_ref` 为解密调用结果，作为 `ConstantExpr` 物化的运行期叶子。
// 参数较多用于直接传递日志上下文，避免为单一调用点引入额外结构体。
#[allow(clippy::too_many_arguments)]
unsafe fn replace_uses_with_runtime_value(
    user: LLVMValueRef,
    global_ref: LLVMValueRef,
    call_val_ref: LLVMValueRef,
    seen_exprs: &FxHashSet<usize>,
    raw_builder: Option<&RawBuilder>,
    tag: &str,
    module: &ModuleRef<'_>,
    global_name: &str,
) -> usize {
    let mut replaced = unsafe { replace_instruction_operand(user, global_ref, call_val_ref) };
    if seen_exprs.is_empty() {
        return replaced;
    }
    unsafe {
        let num_ops = LLVMGetNumOperands(user);
        for idx in 0..num_ops {
            let idx = idx as c_uint;
            let op = LLVMGetOperand(user, idx);
            if !seen_exprs.contains(&(op as usize)) {
                continue;
            }
            let Some(raw_builder) = raw_builder else {
                pwarn!(
                    tag,
                    module,
                    "无法创建 raw builder，跳过常量 {} 的 ConstantExpr 引用改写。",
                    global_name
                );
                continue;
            };
            raw_builder.position_before(user);
            let Some(rebuilt) = materialize_const_expr_with_leaf(
                raw_builder.as_raw(),
                op,
                global_ref,
                call_val_ref,
                0,
            ) else {
                pwarn!(
                    tag,
                    module,
                    "物化常量 {} 的 ConstantExpr 引用失败，跳过该操作数。",
                    global_name
                );
                continue;
            };
            if LLVMIsAInstruction(rebuilt).is_null() {
                pwarn!(
                    tag,
                    module,
                    "ConstantExpr 物化结果不是指令，跳过常量 {} 的该处引用。",
                    global_name
                );
                continue;
            }
            LLVMSetOperand(user, idx, rebuilt);
            replaced += 1;
        }
    }
    replaced
}

/// 判断 ConstantExpr 是否已无任何存活使用者（其用户也全部为死亡的 ConstantExpr）。
/// LLVM 常量池不会回收未使用的 ConstantExpr，其操作数 Use 仍会挂在全局量上。
unsafe fn constant_expr_is_dead(expr_ref: LLVMValueRef, visiting: &mut FxHashSet<usize>) -> bool {
    unsafe {
        if !visiting.insert(expr_ref as usize) {
            return false;
        }
        let mut use_ref = LLVMGetFirstUse(expr_ref);
        let mut dead = true;
        while !use_ref.is_null() {
            let user = LLVMGetUser(use_ref);
            if user.is_null()
                || LLVMIsAConstantExpr(user).is_null()
                || !constant_expr_is_dead(user, visiting)
            {
                dead = false;
                break;
            }
            use_ref = LLVMGetNextUse(use_ref);
        }
        visiting.remove(&(expr_ref as usize));
        dead
    }
}

/// 判断 `value_ref` 的剩余引用是否全部来自不再被任何指令/全局使用的 ConstantExpr。
unsafe fn has_only_dead_const_expr_uses(value_ref: LLVMValueRef) -> bool {
    unsafe {
        let mut use_ref = LLVMGetFirstUse(value_ref);
        if use_ref.is_null() {
            return false;
        }
        let mut visiting = FxHashSet::default();
        while !use_ref.is_null() {
            let user = LLVMGetUser(use_ref);
            if user.is_null()
                || LLVMIsAConstantExpr(user).is_null()
                || !constant_expr_is_dead(user, &mut visiting)
            {
                return false;
            }
            use_ref = LLVMGetNextUse(use_ref);
        }
        true
    }
}

/// 放弃混淆一条常量的原因。调用方必须保持该常量原样，不能先改写再补救。
#[derive(Clone, Copy)]
enum SkipReason {
    /// `byval` / `inalloca` / `sret` / `preallocated` 实参。
    Abi,
    /// 缓冲区对齐低于访问类型大小，或 element atomic memcpy 的 align 无法保留。
    Align,
    /// 未知派生、跟不住的操作码，或超出节点预算。
    Untrackable,
}

/// 扫描得到的对齐事实：栈 alloca 至少要达到 `declared_align`；
/// Lazy 缓冲区低于 `preserve_align` 时必须放弃该常量。
struct PointerUseFacts {
    declared_align: u32,
    preserve_align: u32,
}

/// 指针派生链上的值：地址，或 `ptrtoint` 之后、尚未 `inttoptr` 的整数。
#[derive(Clone, Copy, PartialEq, Eq)]
enum DerivKind {
    Address,
    Int,
}

struct AlignWalk {
    apply: bool,
    natural_align: u32,
    ctx: LLVMContextRef,
    dl: LLVMTargetDataRef,
    declared_align: u32,
    preserve_align: u32,
}

/// `align` 枚举属性 KindID（找不到时返回 0）。
unsafe fn align_attr_kind() -> c_uint {
    unsafe { LLVMGetEnumAttributeKindForName(b"align".as_ptr() as *const c_char, 5) }
}

unsafe fn enum_attr_kind(name: &[u8]) -> c_uint {
    unsafe { LLVMGetEnumAttributeKindForName(name.as_ptr() as *const c_char, name.len()) }
}

fn abi_sensitive_kinds() -> [c_uint; 4] {
    unsafe {
        [
            enum_attr_kind(b"byval"),
            enum_attr_kind(b"inalloca"),
            enum_attr_kind(b"sret"),
            enum_attr_kind(b"preallocated"),
        ]
    }
}

unsafe fn attr_kind_of(attr: LLVMAttributeRef) -> Option<c_uint> {
    unsafe {
        if attr.is_null() || LLVMIsStringAttribute(attr) != 0 {
            None
        } else {
            Some(LLVMGetEnumAttributeKind(attr))
        }
    }
}

/// 枚举某一属性索引上的全部属性。类型属性（`byval` / `sret` 等）不能靠
/// `LLVMGet*EnumAttribute` 按 kind 查到，必须整表比对 kind。
unsafe fn index_has_kind(
    value: LLVMValueRef,
    idx: LLVMAttributeIndex,
    kind: c_uint,
    on_call: bool,
) -> bool {
    if value.is_null() || kind == 0 {
        return false;
    }
    unsafe {
        let count = if on_call {
            LLVMGetCallSiteAttributeCount(value, idx)
        } else {
            LLVMGetAttributeCountAtIndex(value, idx)
        };
        if count == 0 {
            return false;
        }
        let mut attrs = vec![std::ptr::null_mut(); count as usize];
        if on_call {
            LLVMGetCallSiteAttributes(value, idx, attrs.as_mut_ptr());
        } else {
            LLVMGetAttributesAtIndex(value, idx, attrs.as_mut_ptr());
        }
        attrs.iter().any(|&attr| attr_kind_of(attr) == Some(kind))
    }
}

/// 实参（调用点或被调声明）是否带有不能换成栈/堆缓冲区的 ABI 属性。
unsafe fn arg_is_abi_sensitive(
    call_inst: LLVMValueRef,
    callee_fn: LLVMValueRef,
    arg_idx: u32,
) -> bool {
    let attr_idx = (arg_idx + 1) as LLVMAttributeIndex;
    unsafe {
        abi_sensitive_kinds().into_iter().any(|kind| {
            index_has_kind(call_inst, attr_idx, kind, true)
                || index_has_kind(callee_fn, attr_idx, kind, false)
        })
    }
}

unsafe fn callsite_align(call_inst: LLVMValueRef, arg_idx: u32) -> u32 {
    unsafe {
        let kind = align_attr_kind();
        if kind == 0 {
            return 0;
        }
        let attr =
            LLVMGetCallSiteEnumAttribute(call_inst, (arg_idx + 1) as LLVMAttributeIndex, kind);
        if attr.is_null() {
            0
        } else {
            LLVMGetEnumAttributeValue(attr) as u32
        }
    }
}

unsafe fn callee_align(callee_fn: LLVMValueRef, arg_idx: u32) -> u32 {
    if callee_fn.is_null() {
        return 0;
    }
    unsafe {
        let kind = align_attr_kind();
        if kind == 0 {
            return 0;
        }
        let attr =
            LLVMGetEnumAttributeAtIndex(callee_fn, (arg_idx + 1) as LLVMAttributeIndex, kind);
        if attr.is_null() {
            0
        } else {
            LLVMGetEnumAttributeValue(attr) as u32
        }
    }
}

/// 把调用点（以及更高的声明）align 改成 `new_align`，但保留属性本身。
unsafe fn set_call_arg_align(
    ctx: LLVMContextRef,
    call_inst: LLVMValueRef,
    callee_fn: LLVMValueRef,
    arg_idx: u32,
    new_align: u32,
) {
    unsafe {
        let kind = align_attr_kind();
        if kind == 0 || ctx.is_null() || new_align == 0 {
            return;
        }
        let attr_idx = (arg_idx + 1) as LLVMAttributeIndex;
        let attr = LLVMCreateEnumAttribute(ctx, kind, u64::from(new_align));
        if attr.is_null() {
            return;
        }
        LLVMRemoveCallSiteEnumAttribute(call_inst, attr_idx, kind);
        LLVMAddCallSiteAttribute(call_inst, attr_idx, attr);
        if !callee_fn.is_null() {
            let existing = LLVMGetEnumAttributeAtIndex(callee_fn, attr_idx, kind);
            if !existing.is_null() && LLVMGetEnumAttributeValue(existing) > u64::from(new_align) {
                LLVMRemoveEnumAttributeAtIndex(callee_fn, attr_idx, kind);
                LLVMAddAttributeAtIndex(callee_fn, attr_idx, attr);
            }
        }
    }
}

/// 只删除高于 `natural_align` 的普通 align 属性；不提升、也不动等于或更低的承诺。
unsafe fn remove_overaligned_call_arg(
    call_inst: LLVMValueRef,
    callee_fn: LLVMValueRef,
    arg_idx: u32,
    natural_align: u32,
) {
    unsafe {
        let kind = align_attr_kind();
        if kind == 0 {
            return;
        }
        let attr_idx = (arg_idx + 1) as LLVMAttributeIndex;
        let callsite_attr = LLVMGetCallSiteEnumAttribute(call_inst, attr_idx, kind);
        if !callsite_attr.is_null()
            && LLVMGetEnumAttributeValue(callsite_attr) > u64::from(natural_align)
        {
            LLVMRemoveCallSiteEnumAttribute(call_inst, attr_idx, kind);
        }
        if !callee_fn.is_null() {
            let param_attr = LLVMGetEnumAttributeAtIndex(callee_fn, attr_idx, kind);
            if !param_attr.is_null()
                && LLVMGetEnumAttributeValue(param_attr) > u64::from(natural_align)
            {
                LLVMRemoveEnumAttributeAtIndex(callee_fn, attr_idx, kind);
            }
        }
    }
}

unsafe fn type_carries_address(ty: LLVMTypeRef) -> bool {
    if ty.is_null() {
        return false;
    }
    unsafe {
        match LLVMGetTypeKind(ty) {
            LLVMTypeKind::LLVMPointerTypeKind => true,
            LLVMTypeKind::LLVMVectorTypeKind
            | LLVMTypeKind::LLVMScalableVectorTypeKind
            | LLVMTypeKind::LLVMArrayTypeKind => {
                let elem = LLVMGetElementType(ty);
                !elem.is_null() && type_carries_address(elem)
            }
            _ => false,
        }
    }
}

unsafe fn type_is_integer(ty: LLVMTypeRef) -> bool {
    if ty.is_null() {
        return false;
    }
    unsafe {
        match LLVMGetTypeKind(ty) {
            LLVMTypeKind::LLVMIntegerTypeKind => true,
            LLVMTypeKind::LLVMVectorTypeKind | LLVMTypeKind::LLVMScalableVectorTypeKind => {
                let elem = LLVMGetElementType(ty);
                !elem.is_null() && LLVMGetTypeKind(elem) == LLVMTypeKind::LLVMIntegerTypeKind
            }
            _ => false,
        }
    }
}

unsafe fn type_is_scalable(ty: LLVMTypeRef) -> bool {
    if ty.is_null() {
        return false;
    }
    unsafe {
        match LLVMGetTypeKind(ty) {
            LLVMTypeKind::LLVMScalableVectorTypeKind => true,
            LLVMTypeKind::LLVMVectorTypeKind | LLVMTypeKind::LLVMArrayTypeKind => {
                let elem = LLVMGetElementType(ty);
                !elem.is_null() && type_is_scalable(elem)
            }
            _ => false,
        }
    }
}

/// 访问类型的 store size。算不出来就无法证明对齐下限，调用方必须放弃该常量。
unsafe fn type_store_size(dl: LLVMTargetDataRef, ty: LLVMTypeRef) -> Option<u32> {
    if dl.is_null() || ty.is_null() {
        return None;
    }
    unsafe {
        let size = LLVMStoreSizeOfType(dl, ty);
        u32::try_from(size).ok().filter(|size| *size > 0)
    }
}

unsafe fn memory_access_type(inst: LLVMValueRef, opcode: LLVMOpcode) -> Option<LLVMTypeRef> {
    unsafe {
        match opcode {
            LLVMOpcode::LLVMLoad | LLVMOpcode::LLVMAtomicRMW => {
                let ty = LLVMTypeOf(inst);
                (!ty.is_null()).then_some(ty)
            }
            LLVMOpcode::LLVMStore => {
                let val = LLVMGetOperand(inst, 0);
                if val.is_null() {
                    None
                } else {
                    let ty = LLVMTypeOf(val);
                    (!ty.is_null()).then_some(ty)
                }
            }
            LLVMOpcode::LLVMAtomicCmpXchg => {
                let val = LLVMGetOperand(inst, 1);
                if val.is_null() {
                    None
                } else {
                    let ty = LLVMTypeOf(val);
                    (!ty.is_null()).then_some(ty)
                }
            }
            _ => None,
        }
    }
}

fn address_operand_index(opcode: LLVMOpcode) -> Option<u32> {
    match opcode {
        LLVMOpcode::LLVMLoad | LLVMOpcode::LLVMAtomicRMW | LLVMOpcode::LLVMAtomicCmpXchg => Some(0),
        LLVMOpcode::LLVMStore => Some(1),
        _ => None,
    }
}

unsafe fn is_element_unordered_atomic_mem(callee_fn: LLVMValueRef) -> bool {
    unsafe {
        if callee_fn.is_null() || LLVMCountBasicBlocks(callee_fn) != 0 {
            return false;
        }
        let mut name_len = 0usize;
        let name_ptr = LLVMGetValueName2(callee_fn, &mut name_len);
        if name_ptr.is_null() || name_len == 0 {
            return false;
        }
        let name = std::slice::from_raw_parts(name_ptr as *const u8, name_len);
        let mut segments = name.split(|&b| b == b'.');
        segments.next() == Some(&b"llvm"[..])
            && matches!(
                segments.next(),
                Some(b"memcpy") | Some(b"memmove") | Some(b"memset")
            )
            && segments.next() == Some(&b"element"[..])
            && segments.next() == Some(&b"unordered"[..])
            && segments.next() == Some(&b"atomic"[..])
    }
}

/// element size 是第 4 个实参（immarg）。不是常量就无法证明 align 下限。
unsafe fn element_atomic_size(call_inst: LLVMValueRef) -> Option<u32> {
    unsafe {
        if LLVMGetNumArgOperands(call_inst) < 4 {
            return None;
        }
        let elem = LLVMGetOperand(call_inst, 3);
        if elem.is_null() || LLVMIsAConstantInt(elem).is_null() {
            return None;
        }
        let size = LLVMConstIntGetZExtValue(elem);
        u32::try_from(size).ok().filter(|size| *size > 0)
    }
}

unsafe fn is_constant_aggregate(value: LLVMValueRef) -> bool {
    unsafe {
        !LLVMIsAConstantVector(value).is_null()
            || !LLVMIsAConstantArray(value).is_null()
            || !LLVMIsAConstantStruct(value).is_null()
    }
}

fn is_terminal_opcode(opcode: LLVMOpcode) -> bool {
    matches!(
        opcode,
        LLVMOpcode::LLVMICmp
            | LLVMOpcode::LLVMFCmp
            | LLVMOpcode::LLVMRet
            | LLVMOpcode::LLVMSwitch
            | LLVMOpcode::LLVMIndirectBr
            | LLVMOpcode::LLVMUnreachable
            | LLVMOpcode::LLVMResume
    )
}

unsafe fn enqueue_derived(
    value: LLVMValueRef,
    kind: DerivKind,
    worklist: &mut Vec<(LLVMValueRef, DerivKind)>,
) -> Result<(), SkipReason> {
    if value.is_null() {
        return Err(SkipReason::Untrackable);
    }
    unsafe {
        let ty = LLVMTypeOf(value);
        if type_carries_address(ty) {
            worklist.push((value, DerivKind::Address));
            return Ok(());
        }
        if kind == DerivKind::Int && type_is_integer(ty) {
            worklist.push((value, DerivKind::Int));
            return Ok(());
        }
    }
    Err(SkipReason::Untrackable)
}

unsafe fn handle_memory_access(
    inst: LLVMValueRef,
    opcode: LLVMOpcode,
    tracked: LLVMValueRef,
    walk: &mut AlignWalk,
) -> Result<(), SkipReason> {
    let Some(addr_idx) = address_operand_index(opcode) else {
        return Err(SkipReason::Untrackable);
    };
    unsafe {
        if LLVMGetOperand(inst, addr_idx) != tracked {
            // 指针作为值写入内存（如把 `&str` / 切片指针存进栈槽，后续经内存在本函数内
            // 读回）：这不是对缓冲区的对齐访问，内存别名也不在静态派生链上；沿用旧行为
            // 放行该逃逸，只对直接派生链上的访问做对齐约束。
            if opcode == LLVMOpcode::LLVMStore && LLVMGetOperand(inst, 0) == tracked {
                return Ok(());
            }
            return Err(SkipReason::Untrackable);
        }
        let Some(access_ty) = memory_access_type(inst, opcode) else {
            return Err(SkipReason::Untrackable);
        };
        if type_is_scalable(access_ty) {
            return Err(SkipReason::Untrackable);
        }
        let Some(floor) = type_store_size(walk.dl, access_ty) else {
            return Err(SkipReason::Untrackable);
        };
        let current = LLVMGetAlignment(inst);
        let atomic = matches!(
            opcode,
            LLVMOpcode::LLVMAtomicRMW | LLVMOpcode::LLVMAtomicCmpXchg
        ) || LLVMIsAtomic(inst) != 0;
        // 已经低于类型大小的原子访问不能靠混淆“修”成合法，也不要再降到 align 1。
        if atomic && current < floor {
            return Err(SkipReason::Align);
        }
        walk.declared_align = walk.declared_align.max(current).max(floor);
        walk.preserve_align = walk.preserve_align.max(floor);
        if walk.apply && current > walk.natural_align {
            let new_align = walk.natural_align.max(floor);
            if new_align < floor {
                return Err(SkipReason::Align);
            }
            LLVMSetAlignment(inst, new_align as c_uint);
        }
        Ok(())
    }
}

unsafe fn handle_call_alignment(
    call_inst: LLVMValueRef,
    tracked: LLVMValueRef,
    walk: &mut AlignWalk,
) -> Result<(), SkipReason> {
    unsafe {
        let num_args = LLVMGetNumArgOperands(call_inst);
        if LLVMGetOperand(call_inst, num_args) == tracked {
            return Err(SkipReason::Untrackable);
        }
        let called = LLVMGetCalledValue(call_inst);
        let callee_fn = if !called.is_null() && !LLVMIsAFunction(called).is_null() {
            called
        } else {
            std::ptr::null_mut()
        };
        let element_atomic = !callee_fn.is_null() && is_element_unordered_atomic_mem(callee_fn);
        let element_size = if element_atomic {
            Some(element_atomic_size(call_inst).ok_or(SkipReason::Untrackable)?)
        } else {
            None
        };
        for idx in 0..num_args {
            if LLVMGetOperand(call_inst, idx) != tracked {
                continue;
            }
            if arg_is_abi_sensitive(call_inst, callee_fn, idx) {
                return Err(SkipReason::Abi);
            }
            let callsite = callsite_align(call_inst, idx);
            let declared = callsite.max(callee_align(callee_fn, idx));
            if let Some(elem) = element_size {
                // verifier 只看调用点 align，且要求属性存在并不小于元素大小。删掉会 abort。
                if callsite == 0 || callsite < elem {
                    return Err(SkipReason::Align);
                }
                walk.declared_align = walk.declared_align.max(declared).max(elem);
                walk.preserve_align = walk.preserve_align.max(elem);
                if walk.apply && callsite > walk.natural_align {
                    if walk.natural_align < elem {
                        return Err(SkipReason::Align);
                    }
                    set_call_arg_align(walk.ctx, call_inst, callee_fn, idx, walk.natural_align);
                }
            } else {
                walk.declared_align = walk.declared_align.max(declared.max(1));
                if walk.apply {
                    remove_overaligned_call_arg(call_inst, callee_fn, idx, walk.natural_align);
                }
            }
        }
        let ret_ty = LLVMTypeOf(call_inst);
        if type_carries_address(ret_ty) && !LLVMGetFirstUse(call_inst).is_null() {
            return Err(SkipReason::Untrackable);
        }
        Ok(())
    }
}

unsafe fn consider_propagator(
    user: LLVMValueRef,
    opcode: LLVMOpcode,
    tracked: LLVMValueRef,
    kind: DerivKind,
    worklist: &mut Vec<(LLVMValueRef, DerivKind)>,
) -> Result<(), SkipReason> {
    unsafe {
        match opcode {
            LLVMOpcode::LLVMGetElementPtr => {
                if LLVMGetOperand(user, 0) != tracked {
                    return Err(SkipReason::Untrackable);
                }
                enqueue_derived(user, DerivKind::Address, worklist)
            }
            LLVMOpcode::LLVMExtractElement => {
                if LLVMGetOperand(user, 0) != tracked {
                    return Err(SkipReason::Untrackable);
                }
                let ty = LLVMTypeOf(user);
                if type_carries_address(ty) {
                    worklist.push((user, DerivKind::Address));
                    Ok(())
                } else {
                    Err(SkipReason::Untrackable)
                }
            }
            LLVMOpcode::LLVMPtrToInt => {
                let ty = LLVMTypeOf(user);
                if type_is_integer(ty) {
                    worklist.push((user, DerivKind::Int));
                    Ok(())
                } else {
                    Err(SkipReason::Untrackable)
                }
            }
            LLVMOpcode::LLVMIntToPtr | LLVMOpcode::LLVMAddrSpaceCast => {
                enqueue_derived(user, DerivKind::Address, worklist)
            }
            LLVMOpcode::LLVMBitCast => {
                let ty = LLVMTypeOf(user);
                if type_carries_address(ty) {
                    worklist.push((user, DerivKind::Address));
                    Ok(())
                } else if type_is_integer(ty) {
                    worklist.push((user, DerivKind::Int));
                    Ok(())
                } else {
                    Err(SkipReason::Untrackable)
                }
            }
            LLVMOpcode::LLVMSelect | LLVMOpcode::LLVMPHI | LLVMOpcode::LLVMFreeze => {
                enqueue_derived(user, kind, worklist)
            }
            // 整数派生（如 `ptrtoint` 后做地址算术再 `inttoptr`）仍按整数继续跟踪，
            // 后续若出现未知操作码或无法满足的对齐下限，再整段放弃。
            LLVMOpcode::LLVMAdd
            | LLVMOpcode::LLVMSub
            | LLVMOpcode::LLVMMul
            | LLVMOpcode::LLVMAnd
            | LLVMOpcode::LLVMOr
            | LLVMOpcode::LLVMXor
            | LLVMOpcode::LLVMShl
            | LLVMOpcode::LLVMAShr
            | LLVMOpcode::LLVMLShr
            | LLVMOpcode::LLVMTrunc
            | LLVMOpcode::LLVMZExt
            | LLVMOpcode::LLVMSExt
                if kind == DerivKind::Int =>
            {
                let ty = LLVMTypeOf(user);
                if type_is_integer(ty) {
                    worklist.push((user, DerivKind::Int));
                    Ok(())
                } else {
                    Err(SkipReason::Untrackable)
                }
            }
            _ => Err(SkipReason::Untrackable),
        }
    }
}

unsafe fn consider_user(
    user: LLVMValueRef,
    tracked: LLVMValueRef,
    kind: DerivKind,
    walk: &mut AlignWalk,
    worklist: &mut Vec<(LLVMValueRef, DerivKind)>,
) -> Result<(), SkipReason> {
    if user.is_null() {
        return Ok(());
    }
    unsafe {
        if !LLVMIsAInstruction(user).is_null() {
            let opcode = LLVMGetInstructionOpcode(user);
            return match opcode {
                LLVMOpcode::LLVMLoad
                | LLVMOpcode::LLVMStore
                | LLVMOpcode::LLVMAtomicRMW
                | LLVMOpcode::LLVMAtomicCmpXchg => {
                    handle_memory_access(user, opcode, tracked, walk)
                }
                LLVMOpcode::LLVMCall | LLVMOpcode::LLVMInvoke => {
                    handle_call_alignment(user, tracked, walk)
                }
                opcode if is_terminal_opcode(opcode) => Ok(()),
                opcode => consider_propagator(user, opcode, tracked, kind, worklist),
            };
        }
        if !LLVMIsAConstantExpr(user).is_null() {
            return consider_propagator(user, LLVMGetConstOpcode(user), tracked, kind, worklist);
        }
        // `<N x ptr>` 常量是向量 GEP 的基址，必须继续跟，否则 extractelement 后的 load 会漏掉。
        if is_constant_aggregate(user) {
            worklist.push((user, DerivKind::Address));
            return Ok(());
        }
        // 全局常量表持有指针但不产生本函数内的对齐访问；指令级引用另行处理。
        if !LLVMIsAGlobalValue(user).is_null() {
            return Ok(());
        }
        Err(SkipReason::Untrackable)
    }
}

/// 沿指针派生链检查或降级对齐。
///
/// 显式工作表加节点预算，环只靠 `visited` 截断。`ptrtoint`/`inttoptr` 与
/// 结果为 `<N x ptr>` 的向量 GEP（再 `extractelement`）都算派生。未知操作码、
/// 超预算或 ABI 敏感实参失败时，调用方必须放弃整段常量。
unsafe fn walk_pointer_derivations(
    root: LLVMValueRef,
    walk: &mut AlignWalk,
) -> Result<(), SkipReason> {
    let mut worklist = vec![(root, DerivKind::Address)];
    let mut visited = FxHashSet::default();
    let mut nodes = 0usize;
    while let Some((value, kind)) = worklist.pop() {
        if value.is_null() || !visited.insert(value as usize) {
            continue;
        }
        nodes += 1;
        if nodes > ALIGN_DERIV_NODE_BUDGET {
            return Err(SkipReason::Untrackable);
        }
        let mut users = Vec::new();
        unsafe {
            for_each_user(value, |user| users.push(user));
            for user in users {
                consider_user(user, value, kind, walk, &mut worklist)?;
            }
        }
    }
    Ok(())
}

unsafe fn scan_pointer_uses(
    root: LLVMValueRef,
    dl: LLVMTargetDataRef,
) -> Result<PointerUseFacts, SkipReason> {
    let mut walk = AlignWalk {
        apply: false,
        natural_align: 1,
        ctx: std::ptr::null_mut(),
        dl,
        declared_align: 1,
        preserve_align: 1,
    };
    unsafe {
        walk_pointer_derivations(root, &mut walk)?;
    }
    Ok(PointerUseFacts {
        declared_align: walk.declared_align,
        preserve_align: walk.preserve_align,
    })
}

fn lazy_buffer_align(level: u8, bit_width: u8) -> u32 {
    let elem = u32::from(bit_width / 8).max(1);
    if level == 0 { 16u32.max(elem) } else { elem }
}

fn log_pointer_skip(tag: &str, module: &ModuleRef<'_>, name: &str, reason: SkipReason) {
    match reason {
        SkipReason::Abi => pdebug!(
            tag,
            module,
            "常量 {} 跳过：存在 byval/inalloca/sret/preallocated 实参，保持原样。",
            name
        ),
        SkipReason::Align => pdebug!(
            tag,
            module,
            "常量 {} 跳过：对齐不足以覆盖内存访问，保持原样。",
            name
        ),
        SkipReason::Untrackable => pdebug!(
            tag,
            module,
            "常量 {} 跳过：无法跟踪指针派生链（未知操作码或超出节点预算），保持原样。",
            name
        ),
    }
}

/// 在改写引用之前降级。失败表示预扫描与实际图不一致，调用方不得继续替换。
unsafe fn apply_pointer_alignment(
    root: LLVMValueRef,
    natural_align: u32,
    dl: LLVMTargetDataRef,
    ctx: LLVMContextRef,
) -> Result<(), SkipReason> {
    let mut walk = AlignWalk {
        apply: true,
        natural_align: natural_align.max(1),
        ctx,
        dl,
        declared_align: 1,
        preserve_align: 1,
    };
    unsafe { walk_pointer_derivations(root, &mut walk) }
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
        funclet_cache.contains_block(function, block)
    }
}

/// 被调值是否为 `llvm.memcpy.*` / `llvm.memmove.*` / `llvm.memcmp.*` 声明。
///
/// 名称必须按 `.` 分段精确匹配且被调函数不得带函数体：同名定义或仅前缀相似的
/// 普通函数可能读取/逃逸栈指针，不能享受只读内存 intrinsic 豁免。
unsafe fn is_supported_mem_intrinsic_decl(callee_fn: LLVMValueRef) -> bool {
    unsafe {
        if LLVMCountBasicBlocks(callee_fn) != 0 {
            return false;
        }
        let mut name_len = 0usize;
        let name_ptr = LLVMGetValueName2(callee_fn, &mut name_len);
        if name_ptr.is_null() || name_len == 0 {
            return false;
        }
        let name = std::slice::from_raw_parts(name_ptr as *const u8, name_len);
        let mut segments = name.split(|&b| b == b'.');
        let Some(namespace) = segments.next() else {
            return false;
        };
        if namespace != b"llvm" {
            return false;
        }
        let Some(kind) = segments.next() else {
            return false;
        };
        matches!(kind, b"memcpy" | b"memmove" | b"memcmp") && segments.next().is_some()
    }
}

/// `ret` 前是否紧邻 `musttail` 调用（允许中间隔一条 bitcast）。
///
/// `musttail` 必须紧邻 `ret`，返回前插入擦除指令会破坏该约束，因此这类 `ret`
/// 跳过收尾擦除；函数内其它 `ret` 不受影响。
unsafe fn ret_is_musttail_adjacent(ret_inst: LLVMValueRef) -> bool {
    unsafe {
        let mut prev = LLVMGetPreviousInstruction(ret_inst);
        for _ in 0..2 {
            if prev.is_null() {
                return false;
            }
            match LLVMGetInstructionOpcode(prev) {
                LLVMOpcode::LLVMCall => {
                    return LLVMGetTailCallKind(prev) == LLVMTailCallKind::LLVMTailCallKindMustTail;
                }
                LLVMOpcode::LLVMBitCast => prev = LLVMGetPreviousInstruction(prev),
                _ => return false,
            }
        }
        false
    }
}

/// 指针参数“不捕获”属性：兼容 LLVM 21/22 的 `nocapture` 与 LLVM 23 起的
/// `captures(none)`（位掩码为 0）。
///
/// 返回 `Some(true)` 表示明确不捕获，`Some(false)` 表示明确存在捕获成分，
/// `None` 表示未声明。
unsafe fn param_nocapture(value: LLVMValueRef, attr_idx: LLVMAttributeIndex) -> Option<bool> {
    unsafe {
        let legacy = LLVMGetEnumAttributeKindForName(b"nocapture".as_ptr() as *const c_char, 9);
        if legacy != 0 {
            let attr = LLVMGetEnumAttributeAtIndex(value, attr_idx, legacy);
            return (!attr.is_null()).then_some(true);
        }
        let captures = LLVMGetEnumAttributeKindForName(b"captures".as_ptr() as *const c_char, 8);
        if captures == 0 {
            return None;
        }
        let attr = LLVMGetEnumAttributeAtIndex(value, attr_idx, captures);
        if attr.is_null() {
            return None;
        }
        Some(LLVMGetEnumAttributeValue(attr) == 0)
    }
}

/// 调用点版本的 [`param_nocapture`]：`LLVMGetEnumAttributeAtIndex` 只接受
/// Function，调用点必须走 `LLVMGetCallSiteEnumAttribute`。
unsafe fn callsite_param_nocapture(
    call_inst: LLVMValueRef,
    attr_idx: LLVMAttributeIndex,
) -> Option<bool> {
    unsafe {
        let legacy = LLVMGetEnumAttributeKindForName(b"nocapture".as_ptr() as *const c_char, 9);
        if legacy != 0 {
            return (!LLVMGetCallSiteEnumAttribute(call_inst, attr_idx, legacy).is_null())
                .then_some(true);
        }
        let captures = LLVMGetEnumAttributeKindForName(b"captures".as_ptr() as *const c_char, 8);
        if captures == 0 {
            return None;
        }
        let attr = LLVMGetCallSiteEnumAttribute(call_inst, attr_idx, captures);
        if attr.is_null() {
            return None;
        }
        Some(LLVMGetEnumAttributeValue(attr) == 0)
    }
}

/// `value` 是否等于 `target` 或经操作数链（常量表达式 / 聚合常量 / 指令操作数）派生自它。
///
/// 深度受限且不追踪内存，用于 operand bundle 捕获检查；宁可保守拒绝也不放过
/// 间接携带缓冲区指针的 bundle。
unsafe fn value_derives_from(value: LLVMValueRef, target: LLVMValueRef, depth: usize) -> bool {
    if value == target {
        return true;
    }
    if depth >= 8 || value.is_null() {
        return false;
    }
    unsafe {
        if LLVMIsAConstant(value).is_null() && LLVMIsAInstruction(value).is_null() {
            return false;
        }
        let num_ops = LLVMGetNumOperands(value);
        for idx in 0..num_ops {
            let op = LLVMGetOperand(value, idx as c_uint);
            if !op.is_null() && value_derives_from(op, target, depth + 1) {
                return true;
            }
        }
        false
    }
}

/// 检查调用传参是否不会造成栈指针逃逸。
unsafe fn is_call_safe_for_stack_decryption(
    call_inst: LLVMValueRef,
    ptr_val: LLVMValueRef,
) -> bool {
    unsafe {
        // `musttail` 必须紧邻 `ret`，无法在调用返回后、`ret` 前插入擦除指令，
        // 故不能安全回收栈缓冲区明文。
        if LLVMGetTailCallKind(call_inst) == LLVMTailCallKind::LLVMTailCallKindMustTail {
            return false;
        }
        // operand bundle 可携带任意 SSA 值（例如 deopt 捕获指针）：逐个输入检查是否
        // 等于或派生自目标指针，只有真正捕获缓冲区指针时才拒绝。
        let bundle_count = LLVMGetNumOperandBundles(call_inst);
        for bundle_idx in 0..bundle_count {
            let bundle = LLVMGetOperandBundleAtIndex(call_inst, bundle_idx);
            if bundle.is_null() {
                return false;
            }
            let mut captures = false;
            for arg_idx in 0..LLVMGetNumOperandBundleArgs(bundle) {
                let arg = LLVMGetOperandBundleArgAtIndex(bundle, arg_idx);
                if !arg.is_null() && value_derives_from(arg, ptr_val, 0) {
                    captures = true;
                    break;
                }
            }
            LLVMDisposeOperandBundle(bundle);
            if captures {
                return false;
            }
        }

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

        let is_readonly_mem_intrinsic =
            !callee_fn.is_null() && is_supported_mem_intrinsic_decl(callee_fn);

        for arg_idx in 0..num_args {
            let arg = LLVMGetOperand(call_inst, arg_idx);
            if arg != ptr_val {
                continue;
            }
            if is_readonly_mem_intrinsic && arg_idx == 1 {
                continue;
            }
            // sret/byval/inalloca/preallocated 即使带 captures(none)，也不能在调用后
            // memset 掉结果，也不能把实参换成另一块缓冲区。
            if arg_is_abi_sensitive(call_inst, callee_fn, arg_idx) {
                return false;
            }
            let attr_idx = (arg_idx + 1) as LLVMAttributeIndex;
            let callsite = callsite_param_nocapture(call_inst, attr_idx);
            let callee = if callee_fn.is_null() {
                None
            } else {
                param_nocapture(callee_fn, attr_idx)
            };
            // 任一处明确声明了捕获成分即拒绝；否则要求至少一处明确 nocapture。
            if callsite == Some(false)
                || callee == Some(false)
                || (callsite != Some(true) && callee != Some(true))
            {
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
        if block.is_null() {
            return false;
        }
        let function = LLVMGetBasicBlockParent(block);
        if function.is_null() {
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

/// 初筛是否具备栈缓冲区模式预算资格。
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

/// 定位到入口块首个非 Alloca 指令之前。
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

/// 在指定指令前插入 volatile memset 擦除栈缓冲区明文；失败返回 false。
unsafe fn wipe_stack_buffer_before_inst(
    ctx_ref: LLVMContextRef,
    before_inst: LLVMValueRef,
    stack_buf_ref: LLVMValueRef,
    byte_len_val_ref: LLVMValueRef,
    align: u32,
) -> bool {
    unsafe {
        let raw_builder = LLVMCreateBuilderInContext(ctx_ref);
        if raw_builder.is_null() {
            return false;
        }
        LLVMPositionBuilderBefore(raw_builder, before_inst);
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
            // `llvm.memset` 的最后一个参数是 `i1` volatile 标志；`LLVMSetVolatile`
            // 对内存 intrinsic 调用并不修改该参数（在部分 LLVM 版本会把调用误标为
            // tail），因此直接将该操作数置为 `i1 true`。
            let num_args = LLVMGetNumArgOperands(memset_inst);
            if num_args >= 1 {
                let true_i1 = LLVMConstInt(LLVMInt1TypeInContext(ctx_ref), 1, 0);
                LLVMSetOperand(memset_inst, num_args - 1, true_i1);
            }
        }
        LLVMDisposeBuilder(raw_builder);
        !memset_inst.is_null()
    }
}

/// 在用户指令后用 volatile memset 擦除栈缓冲区明文。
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
        wipe_stack_buffer_before_inst(ctx_ref, next_inst, stack_buf_ref, byte_len_val_ref, align);
    }
}

/// 栈解密缓冲区记录：用于函数返回前统一擦除明文。
#[derive(Clone, Copy)]
struct StackBufferRecord {
    func_ref: LLVMValueRef,
    buf_ref: LLVMValueRef,
    byte_len_ref: LLVMValueRef,
    align: u32,
}

/// 在每个 `ret` 前用 volatile memset 清零该函数内使用过的全部栈解密缓冲区。
/// GEP 派生读取等不在单个用户指令后立即擦除的路径依赖此函数收尾。
unsafe fn wipe_stack_buffers_before_rets(
    ctx_ref: LLVMContextRef,
    stack_buffers: &[StackBufferRecord],
) {
    unsafe {
        let mut funcs: Vec<LLVMValueRef> = Vec::new();
        for record in stack_buffers {
            if !funcs.contains(&record.func_ref) {
                funcs.push(record.func_ref);
            }
        }
        for func_ref in funcs {
            let mut rets: Vec<LLVMValueRef> = Vec::new();
            let mut bb = LLVMGetFirstBasicBlock(func_ref);
            while !bb.is_null() {
                let mut inst = LLVMGetFirstInstruction(bb);
                while !inst.is_null() {
                    if LLVMGetInstructionOpcode(inst) == LLVMOpcode::LLVMRet {
                        rets.push(inst);
                    }
                    inst = LLVMGetNextInstruction(inst);
                }
                bb = LLVMGetNextBasicBlock(bb);
            }
            for ret_inst in rets {
                // musttail 必须紧邻 ret；在其间插入 memset 会让 IR 非法，故跳过该 ret
                // 的收尾擦除（栈帧随尾调用释放，仅放弃该路径的防御性清零）。
                if ret_is_musttail_adjacent(ret_inst) {
                    continue;
                }
                for record in stack_buffers
                    .iter()
                    .filter(|record| record.func_ref == func_ref)
                {
                    wipe_stack_buffer_before_inst(
                        ctx_ref,
                        ret_inst,
                        record.buf_ref,
                        record.byte_len_ref,
                        record.align,
                    );
                }
            }
        }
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
        // 模块自带的 DataLayout，不要 Dispose。
        let data_layout = unsafe { LLVMGetModuleDataLayout(inkwell_module.as_mut_ptr()) };

        let mut raw_globals = Vec::new();
        for global in inkwell_module.get_globals() {
            if !global.is_constant() {
                continue;
            }
            let g_name_ref = global.get_name().to_str().unwrap_or("");
            if g_name_ref.starts_with("llvm.")
                || g_name_ref.starts_with("_llvm_resolve_")
                || g_name_ref.starts_with("_llvm_bytes_")
                || g_name_ref.starts_with("_llvm_words_")
                || g_name_ref.starts_with("_llvm_dwords_")
                || g_name_ref.starts_with("_llvm_qwords_")
                || g_name_ref.starts_with("_llvm_dqwords_")
            {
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
            // 明确记录不支持的元素形态，避免静默跳过。
            unsafe {
                let elem_ty = LLVMGetElementType(LLVMTypeOf(array.as_value_ref()));
                if !elem_ty.is_null() {
                    match LLVMGetTypeKind(elem_ty) {
                        LLVMTypeKind::LLVMIntegerTypeKind => {
                            let width = LLVMGetIntTypeWidth(elem_ty);
                            if !matches!(width, 8 | 16 | 32 | 64 | 128) {
                                pdebug!(
                                    tag,
                                    module,
                                    "常量 {} 跳过：不支持的元素位宽 i{}（仅支持 8/16/32/64/128 整数或 half/float/double 位模式）。",
                                    g_name_ref,
                                    width
                                );
                                continue;
                            }
                        }
                        LLVMTypeKind::LLVMHalfTypeKind
                        | LLVMTypeKind::LLVMFloatTypeKind
                        | LLVMTypeKind::LLVMDoubleTypeKind => {}
                        _ => {
                            pdebug!(
                                tag,
                                module,
                                "常量 {} 跳过：不支持的元素类型（仅支持整数或 half/float/double）。",
                                g_name_ref
                            );
                            continue;
                        }
                    }
                }
            }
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

        let mut funclet_cache = FuncletCache::default();
        let mut candidates = Vec::with_capacity(raw_globals.len());
        let mut skipped_for_safety = 0usize;

        for (global, name, bytes, bit_width, level) in raw_globals {
            let global_ref = global.as_value_ref();
            let (inst_users, all_direct_inst) = collect_instruction_users(global_ref);
            if inst_users.is_empty() {
                continue;
            }
            // SAFETY: global_ref 是当前模块的常量；data_layout 是该模块的 DataLayout，
            // 扫描只读 Use 链表，不改写 IR。
            let facts = match unsafe { scan_pointer_uses(global_ref, data_layout) } {
                Ok(facts) => facts,
                Err(reason) => {
                    log_pointer_skip(tag, module, &name, reason);
                    skipped_for_safety += 1;
                    continue;
                }
            };
            let global_align = unsafe { LLVMGetAlignment(global_ref) };
            let elem_align = u32::from(bit_width / 8).max(1);
            let align = facts.declared_align.max(global_align).max(elem_align);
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
                preserve_align: facts.preserve_align,
                inst_users,
            });
        }

        if candidates.is_empty() {
            if skipped_for_safety > 0 {
                pdebug!(tag, module, "当前模块的常量数组因对齐或 ABI 约束保持原样。");
            } else {
                pdebug!(tag, module, "当前模块没有存在指令级引用的常量数组。");
            }
            return PreservedAnalyses::All;
        }

        // 按等级与字节数优先级分配单函数栈预算。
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

        // 预算在生成 IR 前按计划一次性预留：后续 alloca/解密调用失败会跳过该处改写，
        // 但不会回滚预留，最坏情况只是少用预算，保证单函数栈占用不超过上限。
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

        let mut kept = Vec::with_capacity(candidates.len());
        for c in candidates {
            if c.lazy && c.preserve_align > lazy_buffer_align(c.level, c.bit_width) {
                log_pointer_skip(tag, module, &c.name, SkipReason::Align);
                skipped_for_safety += 1;
                continue;
            }
            kept.push(c);
        }
        candidates = kept;
        if candidates.is_empty() {
            pdebug!(tag, module, "当前模块的常量数组因对齐或 ABI 约束保持原样。");
            return PreservedAnalyses::All;
        }

        let non_lazy_count = candidates.iter().filter(|c| !c.lazy).count();
        pinfo!(
            tag,
            module,
            "发现 {} 个待混淆常量数组（其中 {} 个计划启用非 Lazy 栈解密，{} 个使用 Lazy 静态堆解密，单函数栈预算 = {} B），开始批量构建 IR...",
            candidates.len(),
            non_lazy_count,
            candidates.len() - non_lazy_count,
            stack_budget
        );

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

        let ir_str = match to_ir(&fn_codes) {
            Ok(ir) => ir,
            Err(err) => {
                perror!(tag, module, "生成混淆 LLVM IR 失败: {}", err);
                return PreservedAnalyses::All;
            }
        };

        if let Err(err) = link_ir_to_module(&inkwell_module, ir_str, LinkOptions::INTERNALIZE) {
            perror!(tag, module, "链接混淆 IR 到宿主模块失败: {}", err);
            // 链接失败前可能已部分改写宿主模块，保守作废全部分析。
            return PreservedAnalyses::None;
        }

        let builder = context.create_builder();
        let raw_builder = RawBuilder::new(ctx_ref);
        let mut replaced_globals = 0usize;
        let mut replaced_uses = 0usize;
        let mut stack_buffers: Vec<StackBufferRecord> = Vec::new();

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
                let mut recorded_stack_bufs: FxHashSet<usize> = FxHashSet::default();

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
                            if recorded_stack_bufs.insert(stack_buf_ref as usize) {
                                stack_buffers.push(StackBufferRecord {
                                    func_ref: parent_fn,
                                    buf_ref: stack_buf_ref,
                                    byte_len_ref: byte_len_val_ref,
                                    align: required_align,
                                });
                            }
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
                // level 0 桩保证 16 字节对齐；其余 Lazy 堆只保证元素自然对齐。
                // 预扫描已确认可以降到该对齐；先降级再替换，避免堆指针留下高对齐访问。
                let natural_align = lazy_buffer_align(c.level, c.bit_width);
                // SAFETY: 预扫描已确认这条派生链可降级；global_ref / ctx_ref / data_layout
                // 都属于当前模块，只改访问的 align 字段与调用点 align 属性。
                if unsafe {
                    apply_pointer_alignment(global_ref, natural_align, data_layout, ctx_ref)
                }
                .is_err()
                {
                    pwarn!(
                        tag,
                        module,
                        "常量 {} 对齐降级失败，跳过改写并保持原引用。",
                        c.name
                    );
                    continue;
                }
                let const_exprs = unsafe { collect_const_expr_users(global_ref) };
                let seen_exprs: FxHashSet<usize> =
                    const_exprs.iter().map(|&expr| expr as usize).collect();
                for user in c.inst_users {
                    unsafe {
                        let opcode = LLVMGetInstructionOpcode(user);
                        if opcode == LLVMOpcode::LLVMPHI {
                            let mut phi_bb_cache: FxHashMap<LLVMBasicBlockRef, LLVMValueRef> =
                                FxHashMap::default();
                            let incoming_count = LLVMCountIncoming(user);
                            for idx in 0..incoming_count {
                                let in_val = LLVMGetIncomingValue(user, idx);
                                let is_direct = in_val == global_ref;
                                let is_const_expr = seen_exprs.contains(&(in_val as usize));
                                if !is_direct && !is_const_expr {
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
                                let replacement = if is_direct {
                                    call_val_ref
                                } else {
                                    let Some(raw_builder) = raw_builder.as_ref() else {
                                        pwarn!(
                                            tag,
                                            module,
                                            "无法创建 raw builder，跳过常量 {} 的 PHI ConstantExpr 引用。",
                                            c.name
                                        );
                                        continue;
                                    };
                                    raw_builder.position_before(terminator);
                                    let Some(rebuilt) = materialize_const_expr_with_leaf(
                                        raw_builder.as_raw(),
                                        in_val,
                                        global_ref,
                                        call_val_ref,
                                        0,
                                    ) else {
                                        pwarn!(
                                            tag,
                                            module,
                                            "物化常量 {} 的 PHI ConstantExpr 引用失败。",
                                            c.name
                                        );
                                        continue;
                                    };
                                    if LLVMIsAInstruction(rebuilt).is_null() {
                                        pwarn!(
                                            tag,
                                            module,
                                            "ConstantExpr 物化结果不是指令，跳过常量 {} 的 PHI 入边。",
                                            c.name
                                        );
                                        continue;
                                    }
                                    rebuilt
                                };
                                LLVMSetOperand(user, idx, replacement);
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

                            let count = replace_uses_with_runtime_value(
                                user,
                                global_ref,
                                call_val_ref,
                                &seen_exprs,
                                raw_builder.as_ref(),
                                tag,
                                module,
                                &c.name,
                            );
                            if count > 0 {
                                replaced_uses += count;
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
                } else if matches!(c.linkage, Linkage::Internal | Linkage::Private)
                    && has_only_dead_const_expr_uses(global_ref)
                {
                    // 常量池残留的死亡 ConstantExpr 会占用 Use，无法删除全局量；
                    // 运行期已无任何可达使用者，将初始化器清零以消除明文。
                    let zeroed = match c.global.get_value_type() {
                        llvm_pass::inkwell::types::AnyTypeEnum::ArrayType(array_ty) => {
                            c.global.set_initializer(&array_ty.const_zero());
                            true
                        }
                        llvm_pass::inkwell::types::AnyTypeEnum::StructType(struct_ty) => {
                            c.global.set_initializer(&struct_ty.const_zero());
                            true
                        }
                        _ => false,
                    };
                    if zeroed {
                        pdebug!(
                            tag,
                            module,
                            "全局常量 {} 仅剩失效 ConstantExpr 引用，已清零初始化器。",
                            c.name
                        );
                        replaced_globals += 1;
                    } else {
                        pwarn!(
                            tag,
                            module,
                            "全局常量 {} 仅剩失效 ConstantExpr 引用，但类型无法清零，保留原符号。",
                            c.name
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

        // SAFETY: stack_buffers 记录本次改写创建且仍存活的栈缓冲与字节长度常量，
        // ctx_ref 为当前模块上下文；仅在 ret 前插入 volatile memset。
        unsafe {
            wipe_stack_buffers_before_rets(ctx_ref, &stack_buffers);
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
