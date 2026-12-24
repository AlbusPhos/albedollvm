// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/affine_encoding.rs

//! 模 `2^n` 仿射编码运算替换：为选中的标量整数或定长整数向量分配随机奇数乘数
//! 与偏移 `E_K(x) = a*x + b (mod 2^n)`，在编码域内完成加减、乘、取反、常量 `shl`
//! （`c < width`）、`trunc`、`select` 与 `icmp eq/ne` 等封闭运算；不支持的操作在边界处
//! 解码。可编码的 PHI 统一密钥，入边在前驱一侧重编码；其余 PHI 保持明文并由入边解码。
//! 配置见 `[affine_encoding]`，规则键 `affine_encoding`。

use std::ffi::c_uint;

use lib_unknown::rand::core::random_range;
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::builder::Builder;
use llvm_pass::inkwell::types::IntType;
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue, InstructionValue, IntValue};
use llvm_pass::llvm_sys::LLVMTypeKind;
use llvm_pass::llvm_sys::core::{
    LLVMBuildFreeze, LLVMConstInt, LLVMConstIntGetZExtValue, LLVMConstVector, LLVMCountIncoming,
    LLVMDisposeMessage, LLVMGetAggregateElement, LLVMGetBasicBlockTerminator, LLVMGetElementType,
    LLVMGetEntryBasicBlock, LLVMGetFirstInstruction, LLVMGetICmpPredicate, LLVMGetICmpSameSign,
    LLVMGetIncomingBlock, LLVMGetIncomingValue, LLVMGetInstructionOpcode, LLVMGetInstructionParent,
    LLVMGetIntTypeWidth, LLVMGetNSW, LLVMGetNUW, LLVMGetNextInstruction, LLVMGetNumOperandBundles,
    LLVMGetNumOperands, LLVMGetNumSuccessors, LLVMGetOperand, LLVMGetPreviousInstruction,
    LLVMGetSuccessor, LLVMGetTailCallKind, LLVMGetTypeContext, LLVMGetTypeKind, LLVMGetVectorSize,
    LLVMInt64TypeInContext, LLVMIsAArgument, LLVMIsAConstant, LLVMIsAConstantAggregateZero,
    LLVMIsAConstantDataVector, LLVMIsAConstantInt, LLVMIsAConstantVector, LLVMIsAInstruction,
    LLVMPrintValueToString, LLVMReplaceAllUsesWith, LLVMSetICmpSameSign, LLVMSetNSW, LLVMSetNUW,
    LLVMSetOperand, LLVMTypeOf, LLVMVectorType,
};
use llvm_pass::llvm_sys::prelude::{LLVMBasicBlockRef, LLVMTypeRef, LLVMValueRef};
use llvm_pass::llvm_sys::{LLVMIntPredicate, LLVMOpcode, LLVMTailCallKind};
use llvm_pass::{InstructionExt, ModulePass, ModuleRef, PreservedAnalyses};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::utils::conf::CONFIG;
use crate::utils::conf::affine_encoding::AffineEncodingConfig;
use crate::utils::conf::target_func::{FuncSymbol, PassRule, TargetDecision};
use crate::utils::ir_utils::{
    AffineKey, MAX_AFFINE_BIT_WIDTH, block_has_token, block_is_blocked,
    function_has_enum_attribute, is_landing_pad_block, is_non_insertable_eh_opcode, mod_add,
    mod_mul, mod_neg, mod_sub, width_mask,
};
use crate::{pdebug, pinfo};

pub const PASS_NAME: &str = "AffineEncoding";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "affine_encoding";

fn pct_hit(pct: u8) -> bool {
    pct > 0 && random_range(1..=100u8) <= pct
}

fn raw_key(raw: LLVMValueRef) -> usize {
    raw as usize
}

/// 判断把 `new_raw` 绑定到 `key` 是否会覆盖一个不同的既有密钥映射。
fn encoded_key_conflicts(
    encoded: &FxHashMap<usize, AffineKey>,
    new_raw: usize,
    key: AffineKey,
) -> bool {
    encoded
        .get(&new_raw)
        .is_some_and(|&existing| existing != key)
}

/// 迁移替换后的密钥映射：清理旧指令条目并绑定新值；调用方需先排除冲突。
fn bind_replacement_key(
    encoded: &mut FxHashMap<usize, AffineKey>,
    old_raw: usize,
    new_raw: usize,
    key: AffineKey,
) {
    encoded.remove(&old_raw);
    encoded.insert(new_raw, key);
}

fn is_instruction(raw: LLVMValueRef) -> bool {
    // SAFETY: raw 是当前函数/模块内取得的有效 ValueRef（调用方保证非空）；LLVMIsAInstruction 仅只读判定值类别。
    !unsafe { LLVMIsAInstruction(raw) }.is_null()
}

fn is_argument(raw: LLVMValueRef) -> bool {
    // SAFETY: raw 是当前函数/模块内取得的有效 ValueRef（调用方保证非空）；LLVMIsAArgument 仅只读判定是否为函数参数。
    !unsafe { LLVMIsAArgument(raw) }.is_null()
}

fn is_constant(raw: LLVMValueRef) -> bool {
    // SAFETY: raw 是当前函数/模块内取得的有效 ValueRef（调用方保证非空）；LLVMIsAConstant 仅只读判定是否为常量。
    !unsafe { LLVMIsAConstant(raw) }.is_null()
}

/// 标量整数或定长整数向量的形状：元素整型、元素位宽与 lane 数。
#[derive(Debug, Clone, Copy)]
struct IntShape<'ctx> {
    elem_ty: IntType<'ctx>,
    elem_width: u32,
    lanes: u32,
}

fn type_int_shape<'ctx>(ty: LLVMTypeRef) -> Option<IntShape<'ctx>> {
    if ty.is_null() {
        return None;
    }
    // SAFETY: ty 非空且是当前 LLVMContext 的类型对象（由值类型或递归元素类型取得）；仅只读查询 kind、元素类型与 lane 数。
    unsafe {
        match LLVMGetTypeKind(ty) {
            LLVMTypeKind::LLVMIntegerTypeKind => Some(IntShape {
                elem_ty: IntType::new(ty),
                elem_width: LLVMGetIntTypeWidth(ty) as u32,
                lanes: 1,
            }),
            LLVMTypeKind::LLVMVectorTypeKind => {
                let elem = LLVMGetElementType(ty);
                if elem.is_null() || LLVMGetTypeKind(elem) != LLVMTypeKind::LLVMIntegerTypeKind {
                    return None;
                }
                let lanes = LLVMGetVectorSize(ty);
                if lanes == 0 {
                    return None;
                }
                Some(IntShape {
                    elem_ty: IntType::new(elem),
                    elem_width: LLVMGetIntTypeWidth(elem) as u32,
                    lanes,
                })
            }
            _ => None,
        }
    }
}

fn int_shape<'ctx>(raw: LLVMValueRef) -> Option<IntShape<'ctx>> {
    // SAFETY: raw 是当前函数内存活值的非空 ValueRef；LLVMTypeOf 只读返回其所属类型（同一 LLVMContext，调用期间有效）。
    type_int_shape(unsafe { LLVMTypeOf(raw) })
}

fn is_eligible_width(width: u32) -> bool {
    (2..=MAX_AFFINE_BIT_WIDTH).contains(&width)
}

/// 读取整数标量常量；宽于 64 位的常量从 IR 文本按有符号十进制解析为 `u128`，
/// 避免 [`LLVMConstIntGetZExtValue`] 在活跃位超过 64 时断言。
fn scalar_constant_value(raw: LLVMValueRef, width: u32) -> Option<u128> {
    // SAFETY: raw 是当前 LLVMContext 内有效 ValueRef；LLVMIsAConstantInt 只读判定是否为整数常量。
    if unsafe { LLVMIsAConstantInt(raw) }.is_null() {
        return None;
    }
    if width <= 64 {
        // SAFETY: 前项已确认 raw 为有效 ConstantInt 且调用点限定 width <= 64；LLVMConstIntGetZExtValue 读取其零扩展值不会触发活跃位断言。
        return Some((unsafe { LLVMConstIntGetZExtValue(raw) } as u128) & width_mask(width));
    }
    // LLVM 把 i128 常量打印为有符号十进制（如 `i128 -1`），i128 解析覆盖全部位型。
    // SAFETY: raw 是当前 LLVMContext 中存活的整数常量；LLVMPrintValueToString 只读序列化并返回需 LLVMDisposeMessage 释放的 NUL 结尾堆字符串。
    let msg = unsafe { LLVMPrintValueToString(raw) };
    if msg.is_null() {
        return None;
    }
    // SAFETY: msg 已判非空且为 LLVMPrintValueToString 返回的 NUL 结尾字符串，在 Dispose 前有效；CStr 仅只读借用并立即复制。
    let text = unsafe { std::ffi::CStr::from_ptr(msg) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: msg 来自 LLVMPrintValueToString 且已判非空，按 API 约定由 LLVMDisposeMessage 释放一次，之后不再访问。
    unsafe { LLVMDisposeMessage(msg) };
    let token = text.rsplit(' ').next()?;
    let value = token.parse::<i128>().ok()? as u128;
    Some(value & width_mask(width))
}

/// 读取整数常量（标量或 splat 向量）；非 splat 向量返回 `None`，交由边界解码。
fn constant_int_value(raw: LLVMValueRef, width: u32) -> Option<u128> {
    let shape = int_shape(raw)?;
    if shape.lanes == 1 {
        return scalar_constant_value(raw, width);
    }
    // SAFETY: raw 是当前 LLVMContext 内有效的定长向量值；仅按 LLVMIsA* 确认的常量种类读取 operand/element（非常量向量直接返回 None），全部只读。
    unsafe {
        let lanes = shape.lanes;
        let mut value: Option<u128> = None;
        for idx in 0..lanes {
            let lane = if !LLVMIsAConstantVector(raw).is_null() {
                if LLVMGetNumOperands(raw) as u32 != lanes {
                    return None;
                }
                LLVMGetOperand(raw, idx)
            } else if !LLVMIsAConstantDataVector(raw).is_null() {
                LLVMGetAggregateElement(raw, idx)
            } else if !LLVMIsAConstantAggregateZero(raw).is_null() {
                return Some(0);
            } else {
                return None;
            };
            let lane_value = scalar_constant_value(lane, width)?;
            match value {
                Some(prev) if prev != lane_value => return None,
                Some(_) => {}
                None => value = Some(lane_value),
            }
        }
        value
    }
}

fn has_overflow_flags(raw: LLVMValueRef) -> bool {
    // SAFETY: raw 是当前函数内存活指令，调用点已按 opcode 限定为 Add/Sub/Mul/Shl/Trunc 等可带溢出标志的运算；LLVMGetNUW/LLVMGetNSW 只读查询标志位。
    unsafe { LLVMGetNUW(raw) != 0 || LLVMGetNSW(raw) != 0 }
}

/// 仅保留函数自身的可改写性判定；块级形态（EH/token/musttail/bundle/不可达块）
/// 由 [`rewrite_function`] 分类处理，被跳过的函数不做任何修改。
fn should_skip_function(tag: &str, func: FunctionValue<'_>, func_name: &str) -> bool {
    if func.as_global_value().is_declaration() {
        pdebug!(tag, "函数 {} 跳过: 只有声明, 没有函数体", func_name);
        return true;
    }
    if func_name == "rust_eh_personality" {
        pdebug!(tag, "函数 {} 跳过: EH personality 例程不编码", func_name);
        return true;
    }
    if function_has_enum_attribute(func, "naked")
        || function_has_enum_attribute(func, "returns_twice")
    {
        pdebug!(tag, "函数 {} 跳过: 含 naked/returns_twice 属性", func_name);
        return true;
    }
    if func.count_basic_blocks() == 0 {
        pdebug!(tag, "函数 {} 跳过: 没有任何基本块", func_name);
        return true;
    }
    false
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

/// 块内是否含带 operand bundle 的指令（bundle 语义对插入指令敏感）。
fn block_has_operand_bundle(bb: BasicBlock<'_>) -> bool {
    bb.get_instructions().any(|inst| {
        let raw = inst.as_value_ref();
        // SAFETY: raw 是当前块内迭代取得的存活指令 ValueRef；LLVMGetInstructionOpcode 只读返回其 opcode。
        let opcode = unsafe { LLVMGetInstructionOpcode(raw) };
        if !matches!(
            opcode,
            LLVMOpcode::LLVMCall | LLVMOpcode::LLVMInvoke | LLVMOpcode::LLVMCallBr
        ) {
            return false;
        }
        // SAFETY: 仅当 opcode 为 Call/Invoke/CallBr 时调用 LLVMGetNumOperandBundles，
        // 满足其 unwrap<CallBase> 前提；查询只读且不修改 IR。
        (unsafe { LLVMGetNumOperandBundles(raw) }) != 0
    })
}

fn compute_rpo(func: FunctionValue<'_>) -> Vec<llvm_pass::inkwell::basic_block::BasicBlock<'_>> {
    let Some(entry) = func.get_first_basic_block() else {
        return Vec::new();
    };
    let mut visited: FxHashSet<usize> = FxHashSet::default();
    let mut stack: Vec<(llvm_pass::inkwell::basic_block::BasicBlock<'_>, bool)> =
        vec![(entry, false)];
    let mut order = Vec::new();
    while let Some((bb, done)) = stack.pop() {
        let key = bb.as_mut_ptr() as usize;
        if done {
            order.push(bb);
            continue;
        }
        if !visited.insert(key) {
            continue;
        }
        stack.push((bb, true));
        if let Some(term) = bb.get_terminator() {
            let n = term.num_successors();
            for i in 0..n {
                if let Some(succ) = term.get_successor(i) {
                    let succ_key = succ.as_mut_ptr() as usize;
                    if !visited.contains(&succ_key) {
                        stack.push((succ, false));
                    }
                }
            }
        }
    }
    order.reverse();
    order
}

#[derive(Debug, Clone, Copy)]
enum EncOperand<'ctx> {
    Const(u128),
    Var {
        value: IntValue<'ctx>,
        key: AffineKey,
    },
}

struct FunctionRewriter<'a, 'ctx> {
    builder: &'a Builder<'ctx>,
    func: FunctionValue<'ctx>,
    cfg: &'a AffineEncodingConfig,
    /// 边界块：EH pad/token、musttail/受限终结符、operand bundle 与不可达块。
    /// 这些块内不主动改写原指令、不建立 PHI 编码域；普通边界块中的值在消费点
    /// 可紧跟定义处插入编码，opaque 块中的值永不进入编码域。
    boundary_blocks: FxHashSet<usize>,
    /// 其中的值永不进入编码域：EH pad/token 块（不得在其前后插入指令）与不可达块。
    opaque_source_blocks: FxHashSet<usize>,
    encoded: FxHashMap<usize, AffineKey>,
    decode_cache: FxHashMap<usize, LLVMValueRef>,
    encode_cache: FxHashMap<(usize, AffineKey), LLVMValueRef>,
    rekey_cache: FxHashMap<(usize, AffineKey), LLVMValueRef>,
    rewrites: usize,
    non_icmp_rewrites: usize,
    modified: bool,
}

impl<'a, 'ctx> FunctionRewriter<'a, 'ctx> {
    fn new(
        builder: &'a Builder<'ctx>,
        func: FunctionValue<'ctx>,
        cfg: &'a AffineEncodingConfig,
        boundary_blocks: FxHashSet<usize>,
        opaque_source_blocks: FxHashSet<usize>,
    ) -> Self {
        Self {
            builder,
            func,
            cfg,
            boundary_blocks,
            opaque_source_blocks,
            encoded: FxHashMap::default(),
            decode_cache: FxHashMap::default(),
            encode_cache: FxHashMap::default(),
            rekey_cache: FxHashMap::default(),
            rewrites: 0,
            non_icmp_rewrites: 0,
            modified: false,
        }
    }

    fn scalar_const(&self, elem_ty: IntType<'ctx>, value: u128, width: u32) -> IntValue<'ctx> {
        let value = value & width_mask(width);
        if width <= 64 {
            elem_ty.const_int(value as u64, false)
        } else {
            elem_ty.const_int_arbitrary_precision(&[value as u64, (value >> 64) as u64])
        }
    }

    /// 按 `like` 的类型构建常量：标量直接构建，向量构建逐 lane 相同的 splat。
    fn const_int(&self, like: LLVMValueRef, value: u128, width: u32) -> IntValue<'ctx> {
        let Some(shape) = int_shape(like) else {
            // SAFETY: like 由调用方保证是当前 LLVMContext 内的有效整数值，LLVMTypeOf 返回非空类型；IntType::new 仅构造类型句柄且生命周期覆盖调用。
            return self.scalar_const(unsafe { IntType::new(LLVMTypeOf(like)) }, value, width);
        };
        let lane = self.scalar_const(shape.elem_ty, value, width);
        if shape.lanes == 1 {
            return lane;
        }
        // SAFETY: lane 是当前 LLVMContext 中元素整型常量，lanes 向量长度恰为 shape.lanes；LLVMConstVector 按同元素类型构造向量常量，返回值由 Context 持有。
        let raw = unsafe {
            let mut lanes = vec![lane.as_value_ref(); shape.lanes as usize];
            LLVMConstVector(lanes.as_mut_ptr(), shape.lanes)
        };
        self.int_value(raw)
    }

    fn int_value(&self, raw: LLVMValueRef) -> IntValue<'ctx> {
        // SAFETY: raw 是当前 LLVMContext 内非空的整数标量或定长整数向量常量/SSA 值；IntValue::new 仅包装句柄，调用期间该值存活且类型匹配。
        unsafe { IntValue::new(raw) }
    }

    fn raw_inst(raw: LLVMValueRef) -> InstructionValue<'ctx> {
        // SAFETY: raw 是当前函数内存活的非空指令句柄；InstructionValue::new 仅包装句柄，不延长底层指令生命周期，调用期间指令保持存活。
        unsafe { InstructionValue::new(raw) }
    }

    fn position_before_raw(&self, anchor: LLVMValueRef) -> bool {
        if anchor.is_null() || !is_instruction(anchor) {
            return false;
        }
        if !Self::anchor_is_insertable(anchor) {
            return false;
        }
        let inst = Self::raw_inst(anchor);
        self.builder.position_before(&inst);
        true
    }

    /// 插入点是否安全：不在 EH pad / `catchswitch` 之前，也不插进 `musttail` 与 `ret`
    /// 之间（含合法的可选 `bitcast` 前后）。
    fn anchor_is_insertable(anchor: LLVMValueRef) -> bool {
        // SAFETY: anchor 是当前函数内存活的非空指令（调用方已排除空指针）；LLVMGetInstructionOpcode 只读返回 opcode。
        let opcode = unsafe { LLVMGetInstructionOpcode(anchor) };
        if is_non_insertable_eh_opcode(opcode) {
            return false;
        }
        let is_musttail_call = |value: LLVMValueRef| {
            !value.is_null()
                // SAFETY: value 此前已判非空且来自当前指令链，是存活的相邻指令；LLVMGetInstructionOpcode 只读返回 opcode。
                && unsafe { LLVMGetInstructionOpcode(value) } == LLVMOpcode::LLVMCall
                // SAFETY: 前项已确认 value 是当前函数内存活的 Call 指令；LLVMGetTailCallKind 满足调用指令前提，只读查询尾调用种类。
                && unsafe { LLVMGetTailCallKind(value) }
                    == LLVMTailCallKind::LLVMTailCallKindMustTail
        };
        // SAFETY: anchor 是当前函数内存活的指令；LLVMGetPreviousInstruction 只读返回同块前驱指令或空指针。
        let prev = unsafe { LLVMGetPreviousInstruction(anchor) };
        if is_musttail_call(prev) {
            return false;
        }
        if opcode == LLVMOpcode::LLVMRet && !prev.is_null() {
            // SAFETY: prev 已判非空且来自 anchor 同块指令链；LLVMGetInstructionOpcode 只读查询其 opcode。
            if unsafe { LLVMGetInstructionOpcode(prev) } == LLVMOpcode::LLVMBitCast {
                // SAFETY: prev 已确认是锚点前驱中的存活 BitCast 指令；LLVMGetPreviousInstruction 只读返回其同块前驱或空指针。
                let prev2 = unsafe { LLVMGetPreviousInstruction(prev) };
                if is_musttail_call(prev2) {
                    return false;
                }
            }
        }
        true
    }

    /// 值所属块是否为边界块（普通边界块中的值仍可能在消费点按定义后锚点编码）。
    fn in_boundary_block(&self, raw: LLVMValueRef) -> bool {
        // SAFETY: raw 是当前函数内可定位父块的存活指令值；LLVMGetInstructionParent 只读返回所属基本块（空指针由调用方判空）。
        let bb = unsafe { LLVMGetInstructionParent(raw) };
        !bb.is_null() && self.boundary_blocks.contains(&(bb as usize))
    }

    /// 值所属块是否为 opaque 源块（其中的值永不进入编码域）。
    fn in_opaque_block(&self, raw: LLVMValueRef) -> bool {
        // SAFETY: raw 是当前函数内可定位父块的存活指令值；LLVMGetInstructionParent 只读返回所属基本块（空指针由调用方判空）。
        let bb = unsafe { LLVMGetInstructionParent(raw) };
        !bb.is_null() && self.opaque_source_blocks.contains(&(bb as usize))
    }

    fn first_after_phis(bb: LLVMBasicBlockRef) -> LLVMValueRef {
        // SAFETY: bb 是当前函数内存活的基本块（调用方已判非空）；循环仅在 inst 非空时读取 opcode/next，并只读返回首条非 PHI 指令或终结符。
        unsafe {
            let mut inst = LLVMGetFirstInstruction(bb);
            while !inst.is_null() && LLVMGetInstructionOpcode(inst) == LLVMOpcode::LLVMPHI {
                inst = LLVMGetNextInstruction(inst);
            }
            if inst.is_null() {
                LLVMGetBasicBlockTerminator(bb)
            } else {
                inst
            }
        }
    }

    fn entry_anchor(&self) -> LLVMValueRef {
        // SAFETY: self.func 是当前模块内存活且带函数体的函数；LLVMGetEntryBasicBlock 与指令遍历均只读，所有返回指针先判空再解引用。
        unsafe {
            let entry = LLVMGetEntryBasicBlock(self.func.as_value_ref());
            if entry.is_null() {
                return std::ptr::null_mut();
            }
            let mut inst = LLVMGetFirstInstruction(entry);
            while !inst.is_null()
                && matches!(
                    LLVMGetInstructionOpcode(inst),
                    LLVMOpcode::LLVMPHI | LLVMOpcode::LLVMAlloca
                )
            {
                inst = LLVMGetNextInstruction(inst);
            }
            if inst.is_null() {
                LLVMGetBasicBlockTerminator(entry)
            } else {
                inst
            }
        }
    }

    /// 计算在 `v` 定义之后插入指令的锚点（锚点之前的指令位置）。
    fn anchor_after_value(&self, v: LLVMValueRef) -> Option<LLVMValueRef> {
        if v.is_null() {
            return None;
        }
        // SAFETY: v 已判非空且来自当前函数的指令或参数；仅按 is_instruction/is_argument 分支只读查询 opcode、父块、相邻指令或入口锚点，结果先判空。
        unsafe {
            if is_instruction(v) {
                if LLVMGetInstructionOpcode(v) == LLVMOpcode::LLVMPHI {
                    let bb = LLVMGetInstructionParent(v);
                    if bb.is_null() {
                        return None;
                    }
                    let anchor = Self::first_after_phis(bb);
                    return (!anchor.is_null()).then_some(anchor);
                }
                let next = LLVMGetNextInstruction(v);
                return (!next.is_null()).then_some(next);
            }
            if is_argument(v) {
                let anchor = self.entry_anchor();
                return (!anchor.is_null()).then_some(anchor);
            }
        }
        None
    }

    fn fallback_anchor(fallback: LLVMValueRef) -> Option<LLVMValueRef> {
        (is_instruction(fallback) && !fallback.is_null()).then_some(fallback)
    }

    fn build_mul_const(
        &self,
        value: IntValue<'ctx>,
        coeff: u128,
        width: u32,
        name: &str,
    ) -> Option<IntValue<'ctx>> {
        let coeff = coeff & width_mask(width);
        if coeff == 0 {
            return Some(self.const_int(value.as_value_ref(), 0, width));
        }
        if coeff == 1 {
            return Some(value);
        }
        let c = self.const_int(value.as_value_ref(), coeff, width);
        self.builder.build_int_mul(value, c, name).ok()
    }

    fn build_add_const(
        &self,
        value: IntValue<'ctx>,
        offset: u128,
        width: u32,
        name: &str,
    ) -> Option<IntValue<'ctx>> {
        let offset = offset & width_mask(width);
        if offset == 0 {
            return Some(value);
        }
        let c = self.const_int(value.as_value_ref(), offset, width);
        self.builder.build_int_add(value, c, name).ok()
    }

    fn build_sub_const(
        &self,
        value: IntValue<'ctx>,
        offset: u128,
        width: u32,
        name: &str,
    ) -> Option<IntValue<'ctx>> {
        let offset = offset & width_mask(width);
        if offset == 0 {
            return Some(value);
        }
        let c = self.const_int(value.as_value_ref(), offset, width);
        self.builder.build_int_sub(value, c, name).ok()
    }

    /// 构建 `Σ coeff_i * value_i + offset (mod 2^width)`。
    fn build_linear(
        &self,
        like: LLVMValueRef,
        width: u32,
        terms: &[(IntValue<'ctx>, u128)],
        offset: u128,
        name: &str,
    ) -> Option<IntValue<'ctx>> {
        let mask = width_mask(width);
        let mut acc: Option<IntValue<'ctx>> = None;
        for &(value, coeff) in terms {
            let coeff = coeff & mask;
            if coeff == 0 {
                continue;
            }
            let term = self.build_mul_const(value, coeff, width, &format!("{name}.term"))?;
            acc = Some(match acc {
                Some(prev) => self
                    .builder
                    .build_int_add(prev, term, &format!("{name}.sum"))
                    .ok()?,
                None => term,
            });
        }
        let result = match acc {
            Some(value) => value,
            None => self.const_int(like, 0, width),
        };
        self.build_add_const(result, offset, width, &format!("{name}.res"))
    }

    /// 为明文非恒定值生成编码值 `a*v + b`，并缓存。
    fn encode_plain_raw(
        &mut self,
        raw: LLVMValueRef,
        key: AffineKey,
        width: u32,
        fallback_before: LLVMValueRef,
    ) -> Option<LLVMValueRef> {
        if raw.is_null() || is_constant(raw) || self.in_opaque_block(raw) {
            return None;
        }
        if self
            .encoded
            .get(&raw_key(raw))
            .is_some_and(|existing| *existing == key)
        {
            return Some(raw);
        }
        let cache_key = (raw_key(raw), key);
        if let Some(&cached) = self.encode_cache.get(&cache_key) {
            return Some(cached);
        }
        let anchor = if self.in_boundary_block(raw) {
            // 边界块（invoke/musttail/bundle）中的值：只有紧跟定义且锚点可插入时才可用，
            // 不退回调用点，避免把编码指令放进终结符之后。
            let anchor = self.anchor_after_value(raw)?;
            if !Self::anchor_is_insertable(anchor) {
                return None;
            }
            anchor
        } else {
            self.anchor_after_value(raw)
                .or_else(|| Self::fallback_anchor(fallback_before))?
        };
        if !self.position_before_raw(anchor) {
            return None;
        }
        self.modified = true;
        let value = self.int_value(raw);
        let mut result = value;
        if key.a != 1 {
            let c = self.const_int(raw, key.a, width);
            result = self.builder.build_int_mul(value, c, "ae.enc.mul").ok()?;
        }
        if key.b != 0 {
            let c = self.const_int(raw, key.b, width);
            result = self.builder.build_int_add(result, c, "ae.enc.add").ok()?;
        }
        let out_raw = result.as_value_ref();
        self.encoded.insert(raw_key(out_raw), key);
        self.encode_cache.insert(cache_key, out_raw);
        Some(out_raw)
    }

    /// 将明文/已编码值统一转换为目标密钥；常量折叠为常量。
    fn value_in_key(
        &mut self,
        raw: LLVMValueRef,
        width: u32,
        target: AffineKey,
        fallback_before: LLVMValueRef,
    ) -> Option<LLVMValueRef> {
        if let Some(c) = constant_int_value(raw, width) {
            return Some(
                self.const_int(raw, target.encode_const(c, width), width)
                    .as_value_ref(),
            );
        }
        if is_constant(raw) {
            return None;
        }
        if let Some(src_key) = self.encoded.get(&raw_key(raw)).copied() {
            if src_key == target {
                return Some(raw);
            }
            return self.rekey_encoded_raw(raw, src_key, target, width, fallback_before);
        }
        self.encode_plain_raw(raw, target, width, fallback_before)
    }

    fn rekey_encoded_raw(
        &mut self,
        raw: LLVMValueRef,
        src_key: AffineKey,
        target: AffineKey,
        width: u32,
        fallback_before: LLVMValueRef,
    ) -> Option<LLVMValueRef> {
        if src_key == target {
            return Some(raw);
        }
        let cache_key = (raw_key(raw), target);
        if let Some(&cached) = self.rekey_cache.get(&cache_key) {
            return Some(cached);
        }
        let p = src_key.ratio_to(target, width);
        let offset = mod_sub(target.b, mod_mul(p, src_key.b, width), width);
        let anchor = self
            .anchor_after_value(raw)
            .or_else(|| Self::fallback_anchor(fallback_before))?;
        if !self.position_before_raw(anchor) {
            return None;
        }
        self.modified = true;
        let value = self.int_value(raw);
        let ty = value.get_type();
        if p == 1 && offset == 0 {
            self.rekey_cache.insert(cache_key, raw);
            return Some(raw);
        }
        let result = self.build_linear(raw, width, &[(value, p)], offset, "ae.rekey")?;
        let out_raw = result.as_value_ref();
        self.encoded.insert(raw_key(out_raw), target);
        self.rekey_cache.insert(cache_key, out_raw);
        Some(out_raw)
    }

    /// 为明文操作数准备编码形式；常量返回 `Const`。
    fn prepare_operand(
        &mut self,
        raw: LLVMValueRef,
        width: u32,
        target: AffineKey,
        fallback_before: LLVMValueRef,
    ) -> Option<EncOperand<'ctx>> {
        if let Some(c) = constant_int_value(raw, width) {
            return Some(EncOperand::Const(c));
        }
        if is_constant(raw) {
            return None;
        }
        if let Some(key) = self.encoded.get(&raw_key(raw)).copied() {
            return Some(EncOperand::Var {
                value: self.int_value(raw),
                key,
            });
        }
        let enc_raw = self.encode_plain_raw(raw, target, width, fallback_before)?;
        let value = self.int_value(enc_raw);
        Some(EncOperand::Var { value, key: target })
    }

    /// 将编码值解码回明文并缓存（插入在编码值定义之后）。
    fn ensure_plain_raw(
        &mut self,
        raw: LLVMValueRef,
        fallback_before: LLVMValueRef,
    ) -> Option<LLVMValueRef> {
        let Some(key) = self.encoded.get(&raw_key(raw)).copied() else {
            return Some(raw);
        };
        if let Some(&cached) = self.decode_cache.get(&raw_key(raw)) {
            return Some(cached);
        }
        let width = int_shape(raw)?.elem_width;
        let anchor = self
            .anchor_after_value(raw)
            .or_else(|| Self::fallback_anchor(fallback_before))?;
        if !self.position_before_raw(anchor) {
            return None;
        }
        self.modified = true;
        let value = self.int_value(raw);
        let mut result = self.build_sub_const(value, key.b, width, "ae.dec.sub")?;
        if key.a_inv != 1 {
            let c = self.const_int(raw, key.a_inv, width);
            result = self.builder.build_int_mul(result, c, "ae.dec.mul").ok()?;
        }
        let plain = result.as_value_ref();
        self.decode_cache.insert(raw_key(raw), plain);
        self.modified = true;
        Some(plain)
    }

    fn decode_operands_boundary(&mut self, raw: LLVMValueRef) {
        // SAFETY: raw 是当前函数内存活的非空指令；LLVMGetNumOperands 只读返回其操作数个数。
        let num_ops = unsafe { LLVMGetNumOperands(raw) };
        for idx in 0..num_ops {
            let idx = idx as c_uint;
            // SAFETY: raw 是存活指令且 idx < num_ops；LLVMGetOperand 只读按有效索引取得操作数，返回句柄在调用期间有效。
            let op = unsafe { LLVMGetOperand(raw, idx) };
            if op.is_null() || !self.encoded.contains_key(&raw_key(op)) {
                continue;
            }
            if let Some(plain) = self.ensure_plain_raw(op, raw)
                && plain != op
            {
                // SAFETY: raw 是当前函数内存活指令且 idx < num_ops，plain 为同 LLVMContext 同类型的有效值（由解码同型编码值得到）；LLVMSetOperand 维护旧/新 Use 链。
                unsafe { LLVMSetOperand(raw, idx, plain) };
                self.modified = true;
            }
        }
    }

    fn choose_output_key(&self, width: u32, operands: &[LLVMValueRef]) -> AffineKey {
        if !pct_hit(self.cfg.rekey_pct) {
            for &op in operands {
                if let Some(&key) = self.encoded.get(&raw_key(op))
                    && is_eligible_width(width)
                {
                    return key;
                }
            }
        }
        AffineKey::random(width)
    }

    fn replace_with_encoded(
        &mut self,
        raw: LLVMValueRef,
        result: IntValue<'ctx>,
        key: AffineKey,
    ) -> bool {
        let old_inst = Self::raw_inst(raw);
        let debug_location = old_inst.get_debug_location();
        let old_name = old_inst
            .get_name()
            .and_then(|name| name.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let mut new_raw = result.as_value_ref();
        // 结果位型恰为已有编码 SSA 值但密钥不同：复制出独立 SSA 值，
        // 禁止覆盖旧编码值的密钥映射（否则其后续使用者会按错误密钥解码）。
        if encoded_key_conflicts(&self.encoded, raw_key(new_raw), key) {
            self.modified = true;
            let dup =
                // SAFETY: builder 属于当前 LLVMContext 且插入点已定位到 raw 之前；new_raw 为同 LLVMContext 同类型有效值；
                // LLVMBuildFreeze 在当前位置生成新 SSA 指令，c"ae.copy" 是静态 NUL 结尾名称。
                unsafe { LLVMBuildFreeze(self.builder.as_mut_ptr(), new_raw, c"ae.copy".as_ptr()) };
            if dup.is_null() {
                return false;
            }
            new_raw = dup;
        }
        let new_value = self.int_value(new_raw);
        if new_raw != raw {
            if !old_name.is_empty() {
                new_value.set_name(&old_name);
            }
            if let Some(location) = debug_location
                && is_instruction(new_raw)
            {
                let new_inst = Self::raw_inst(new_raw);
                // 仅在没有已有 !dbg 时继承旧指令位置，避免覆盖复用值自身的调试信息。
                if new_inst.get_debug_location().is_none() {
                    new_inst.set_debug_location(Some(location));
                }
            }
        }
        // 清理旧指令的映射与缓存，防止指针复用后命中过期条目。
        let old_key = raw_key(raw);
        self.decode_cache.remove(&old_key);
        self.encode_cache.retain(|(value, _), _| *value != old_key);
        self.rekey_cache.retain(|(value, _), _| *value != old_key);
        // SAFETY: raw 是当前函数内存活指令，new_raw 为同 LLVMContext 同类型且已插入定义的新值；LLVMReplaceAllUsesWith 只重写 Use 链，随后才删除旧指令。
        unsafe { LLVMReplaceAllUsesWith(raw, new_raw) };
        old_inst.erase_from_basic_block();
        bind_replacement_key(&mut self.encoded, old_key, raw_key(new_raw), key);
        self.modified = true;
        self.rewrites += 1;
        self.non_icmp_rewrites += 1;
        true
    }

    fn rewrite_add_sub(&mut self, raw: LLVMValueRef, width: u32, is_sub: bool) -> bool {
        // SAFETY: raw 是当前函数内存活的 Add/Sub 指令，索引 0 为有效操作数；LLVMGetOperand 只读取出该操作数。
        let op0 = unsafe { LLVMGetOperand(raw, 0) };
        // SAFETY: raw 是当前函数内存活的 Add/Sub 指令，索引 1 为有效操作数；LLVMGetOperand 只读取出该操作数。
        let op1 = unsafe { LLVMGetOperand(raw, 1) };
        let Some(s0) = int_shape(op0) else {
            return false;
        };
        let Some(s1) = int_shape(op1) else {
            return false;
        };
        if s0.elem_width != width || s1.elem_width != width || s0.lanes != s1.lanes {
            return false;
        }
        if (is_constant(op0) && constant_int_value(op0, width).is_none())
            || (is_constant(op1) && constant_int_value(op1, width).is_none())
        {
            return false;
        }
        let out_key = self.choose_output_key(width, &[op0, op1]);
        let Some(op0_rep) = self.prepare_operand(op0, width, out_key, raw) else {
            return false;
        };
        let Some(op1_rep) = self.prepare_operand(op1, width, out_key, raw) else {
            return false;
        };
        if matches!(op0_rep, EncOperand::Const(_)) && matches!(op1_rep, EncOperand::Const(_)) {
            return false;
        }
        let signs: [i64; 2] = if is_sub { [1, -1] } else { [1, 1] };
        let mut terms: Vec<(IntValue<'ctx>, u128)> = Vec::new();
        let mut offset = out_key.b;
        for (rep, sign) in [(op0_rep, signs[0]), (op1_rep, signs[1])] {
            match rep {
                EncOperand::Const(c) => {
                    let contribution = mod_mul(out_key.a, c, width);
                    offset = if sign > 0 {
                        mod_add(offset, contribution, width)
                    } else {
                        mod_sub(offset, contribution, width)
                    };
                }
                EncOperand::Var { value, key } => {
                    let p = key.ratio_to(out_key, width);
                    let signed_p = if sign > 0 { p } else { mod_neg(p, width) };
                    terms.push((value, signed_p));
                    let p_b = mod_mul(p, key.b, width);
                    offset = if sign > 0 {
                        mod_sub(offset, p_b, width)
                    } else {
                        mod_add(offset, p_b, width)
                    };
                }
            }
        }
        if terms.is_empty() {
            return false;
        }
        if !self.position_before_raw(raw) {
            return false;
        }
        self.modified = true;
        let Some(result) = self.build_linear(raw, width, &terms, offset, "ae.addsub") else {
            return false;
        };
        self.replace_with_encoded(raw, result, out_key)
    }

    fn rewrite_mul_const(
        &mut self,
        raw: LLVMValueRef,
        width: u32,
        var_raw: LLVMValueRef,
        c: u128,
    ) -> bool {
        let c = c & width_mask(width);
        if c == 0 || is_constant(var_raw) {
            return false;
        }
        let out_key = self.choose_output_key(width, &[var_raw]);
        let Some(rep) = self.prepare_operand(var_raw, width, out_key, raw) else {
            return false;
        };
        let (value, q, offset) = match rep {
            EncOperand::Const(_) => return false,
            EncOperand::Var { value, key } => {
                let q = mod_mul(mod_mul(out_key.a, c, width), key.a_inv, width);
                let offset = mod_sub(out_key.b, mod_mul(q, key.b, width), width);
                (value, q, offset)
            }
        };
        if q == 0 {
            return false;
        }
        if !self.position_before_raw(raw) {
            return false;
        }
        self.modified = true;
        let Some(result) = self.build_linear(raw, width, &[(value, q)], offset, "ae.mulc") else {
            return false;
        };
        self.replace_with_encoded(raw, result, out_key)
    }

    fn rewrite_mul(&mut self, raw: LLVMValueRef, width: u32) -> bool {
        // SAFETY: raw 是当前函数内存活的 Mul 指令，索引 0 为有效操作数；LLVMGetOperand 只读取出该操作数。
        let op0 = unsafe { LLVMGetOperand(raw, 0) };
        // SAFETY: raw 是当前函数内存活的 Mul 指令，索引 1 为有效操作数；LLVMGetOperand 只读取出该操作数。
        let op1 = unsafe { LLVMGetOperand(raw, 1) };
        let Some(s0) = int_shape(op0) else {
            return false;
        };
        let Some(s1) = int_shape(op1) else {
            return false;
        };
        if s0.elem_width != width || s1.elem_width != width || s0.lanes != s1.lanes {
            return false;
        }
        let c0 = constant_int_value(op0, width);
        let c1 = constant_int_value(op1, width);
        if c0.is_some() && c1.is_some() {
            return false;
        }
        if let Some(c0) = c0 {
            return self.rewrite_mul_const(raw, width, op1, c0);
        }
        if let Some(c1) = c1 {
            return self.rewrite_mul_const(raw, width, op0, c1);
        }
        if is_constant(op0) || is_constant(op1) {
            return false;
        }
        let out_key = self.choose_output_key(width, &[op0, op1]);
        let Some(rep0) = self.prepare_operand(op0, width, out_key, raw) else {
            return false;
        };
        let Some(rep1) = self.prepare_operand(op1, width, out_key, raw) else {
            return false;
        };
        let (EncOperand::Var { value: v0, key: k0 }, EncOperand::Var { value: v1, key: k1 }) =
            (rep0, rep1)
        else {
            return false;
        };
        if !self.position_before_raw(raw) {
            return false;
        }
        self.modified = true;
        let Some(t0) = self.build_sub_const(v0, k0.b, width, "ae.mul.sub0") else {
            return false;
        };
        let Some(t1) = self.build_sub_const(v1, k1.b, width, "ae.mul.sub1") else {
            return false;
        };
        let Some(product) = self.builder.build_int_mul(t0, t1, "ae.mul.prod").ok() else {
            return false;
        };
        let q = mod_mul(mod_mul(out_key.a, k0.a_inv, width), k1.a_inv, width);
        let Some(scaled) = self.build_mul_const(product, q, width, "ae.mul.scale") else {
            return false;
        };
        let Some(result) = self.build_add_const(scaled, out_key.b, width, "ae.mul.res") else {
            return false;
        };
        self.replace_with_encoded(raw, result, out_key)
    }

    fn rewrite_not(&mut self, raw: LLVMValueRef, width: u32, operand_raw: LLVMValueRef) -> bool {
        if is_constant(operand_raw) {
            return false;
        }
        let out_key = self.choose_output_key(width, &[operand_raw]);
        let Some(rep) = self.prepare_operand(operand_raw, width, out_key, raw) else {
            return false;
        };
        match rep {
            EncOperand::Const(_) => false,
            EncOperand::Var { value, key } => {
                let p = key.ratio_to(out_key, width);
                let coeff = mod_neg(p, width);
                let offset = mod_add(
                    mod_add(out_key.b, mod_mul(p, key.b, width), width),
                    mod_neg(out_key.a, width),
                    width,
                );
                if !self.position_before_raw(raw) {
                    return false;
                }
                self.modified = true;
                let Some(result) =
                    self.build_linear(raw, width, &[(value, coeff)], offset, "ae.not")
                else {
                    return false;
                };
                self.replace_with_encoded(raw, result, out_key)
            }
        }
    }

    fn rewrite_select(&mut self, raw: LLVMValueRef, width: u32) -> bool {
        // SAFETY: raw 是当前函数内存活的 Select 指令，索引 0 为条件操作数；LLVMGetOperand 只读取出条件值。
        let cond = unsafe { LLVMGetOperand(raw, 0) };
        let Some(cond_shape) = int_shape(cond) else {
            return false;
        };
        // 条件可以是标量 i1，也可以是与数据同 lane 数的 <N x i1>。
        if cond_shape.elem_width != 1 {
            return false;
        }
        if self.encoded.contains_key(&raw_key(cond)) {
            return false;
        }

        // SAFETY: raw 是当前函数内存活的 Select 指令，索引 1 为真值操作数；LLVMGetOperand 只读取出该值。
        let op_true = unsafe { LLVMGetOperand(raw, 1) };
        // SAFETY: raw 是当前函数内存活的 Select 指令，索引 2 为假值操作数；LLVMGetOperand 只读取出该值。
        let op_false = unsafe { LLVMGetOperand(raw, 2) };
        let Some(s_true) = int_shape(op_true) else {
            return false;
        };
        let Some(s_false) = int_shape(op_false) else {
            return false;
        };
        if s_true.elem_width != width
            || s_false.elem_width != width
            || s_true.lanes != s_false.lanes
            || (cond_shape.lanes != 1 && cond_shape.lanes != s_true.lanes)
        {
            return false;
        }
        if (is_constant(op_true) && constant_int_value(op_true, width).is_none())
            || (is_constant(op_false) && constant_int_value(op_false, width).is_none())
        {
            return false;
        }
        let out_key = self.choose_output_key(width, &[op_true, op_false]);
        let Some(enc_true) = self.value_in_key(op_true, width, out_key, raw) else {
            return false;
        };
        let Some(enc_false) = self.value_in_key(op_false, width, out_key, raw) else {
            return false;
        };
        // SAFETY: raw 是当前函数内存活的 Select 指令；enc_true/enc_false 与原操作数同 LLVMContext 同类型（已验证宽度与 lane 一致），
        // LLVMSetOperand 分别更新索引 1/2 的 Use 链且保持结果类型不变。
        unsafe {
            LLVMSetOperand(raw, 1, enc_true);
            LLVMSetOperand(raw, 2, enc_false);
        }
        self.encoded.insert(raw_key(raw), out_key);
        self.modified = true;
        self.rewrites += 1;
        self.non_icmp_rewrites += 1;
        true
    }

    fn rewrite_trunc(&mut self, raw: LLVMValueRef, result_width: u32) -> bool {
        // SAFETY: raw 是当前函数内存活的 Trunc 指令，索引 0 为源操作数；LLVMGetOperand 只读取出该值。
        let src = unsafe { LLVMGetOperand(raw, 0) };
        let Some(src_shape) = int_shape(src) else {
            return false;
        };
        let Some(result_shape) = int_shape(raw) else {
            return false;
        };
        let src_width = src_shape.elem_width;
        if !is_eligible_width(src_width)
            || src_width <= result_width
            || src_shape.lanes != result_shape.lanes
        {
            return false;
        }
        if is_constant(src) {
            return false;
        }
        // 仅在 poison_refinement_enabled 时带标志的 trunc 才会走到这里。标志留到
        // 编码成功且确定改写后再清：invoke 结果无法在定义后插入编码，提前清
        // nsw/nuw 会在失败且 modified 仍为 false 时丢掉原标志。
        let clear_flags = has_overflow_flags(raw);
        let src_key = if let Some(key) = self.encoded.get(&raw_key(src)).copied() {
            key
        } else {
            let key = AffineKey::random(src_width);
            let Some(enc_src) = self.encode_plain_raw(src, key, src_width, raw) else {
                return false;
            };
            // SAFETY: raw 是当前函数内存活的 Trunc 指令；enc_src 与原操作数 0（src）同 LLVMContext 同类型，LLVMSetOperand 更新对应 Use 链。
            unsafe { LLVMSetOperand(raw, 0, enc_src) };
            key
        };
        if clear_flags {
            // SAFETY: raw 是当前函数内存活的 Trunc 指令且调用点已确认存在溢出标志；LLVMSetNSW/LLVMSetNUW 仅清零标志位，不改变操作数或 Use 链。
            unsafe {
                LLVMSetNSW(raw, 0);
                LLVMSetNUW(raw, 0);
            }
            self.modified = true;
        }
        let out_key = src_key.truncated(result_width);
        if out_key.a == 1 && out_key.b == 0 {
            // 截断后的密钥恰为恒等映射：结果已经是明文，不再登记为编码值。
            self.rewrites += 1;
            self.non_icmp_rewrites += 1;
            self.modified = true;
            return true;
        }
        self.encoded.insert(raw_key(raw), out_key);
        self.rewrites += 1;
        self.non_icmp_rewrites += 1;
        self.modified = true;
        true
    }

    fn process_icmp(&mut self, raw: LLVMValueRef) {
        // SAFETY: raw 是当前函数内存活的 ICmp 指令；LLVMGetICmpSameSign 只读查询 samesign 标志。
        let same_sign = unsafe { LLVMGetICmpSameSign(raw) } != 0;
        // SAFETY: raw 是当前函数内存活的 ICmp 指令；LLVMGetICmpPredicate 只读返回比较谓词。
        let pred = unsafe { LLVMGetICmpPredicate(raw) };
        let is_eq_ne = matches!(
            pred,
            LLVMIntPredicate::LLVMIntEQ | LLVMIntPredicate::LLVMIntNE
        );
        // samesign 的 poison 条件依赖明文符号位；编码改变符号位后必须清除该标志，
        // 否则可能引入原程序不存在的 poison（非精化）。仅在显式开启时处理 eq/ne。
        let refine_same_sign = same_sign && self.cfg.poison_refinement_enabled && is_eq_ne;
        if same_sign && !refine_same_sign {
            self.decode_operands_boundary(raw);
            return;
        }
        if !is_eq_ne {
            self.decode_operands_boundary(raw);
            return;
        }
        // SAFETY: raw 是当前函数内存活的 ICmp 指令，索引 0 为有效操作数；LLVMGetOperand 只读取出该值。
        let op0 = unsafe { LLVMGetOperand(raw, 0) };
        // SAFETY: raw 是当前函数内存活的 ICmp 指令，索引 1 为有效操作数；LLVMGetOperand 只读取出该值。
        let op1 = unsafe { LLVMGetOperand(raw, 1) };
        let Some(shape0) = int_shape(op0) else {
            self.decode_operands_boundary(raw);
            return;
        };
        let Some(shape1) = int_shape(op1) else {
            self.decode_operands_boundary(raw);
            return;
        };
        let width = shape0.elem_width;
        if shape1.elem_width != width || shape0.lanes != shape1.lanes || !is_eligible_width(width) {
            self.decode_operands_boundary(raw);
            return;
        }
        let key0 = self.encoded.get(&raw_key(op0)).copied();
        let key1 = self.encoded.get(&raw_key(op1)).copied();
        let Some(target_key) = key0.or(key1) else {
            self.decode_operands_boundary(raw);
            return;
        };
        if (is_constant(op0) && constant_int_value(op0, width).is_none())
            || (is_constant(op1) && constant_int_value(op1, width).is_none())
        {
            self.decode_operands_boundary(raw);
            return;
        }
        let Some(enc0) = self.value_in_key(op0, width, target_key, raw) else {
            self.decode_operands_boundary(raw);
            return;
        };
        let Some(enc1) = self.value_in_key(op1, width, target_key, raw) else {
            self.decode_operands_boundary(raw);
            return;
        };
        // SAFETY: raw 是当前函数内存活的 ICmp 指令；enc0/enc1 与原操作数同 LLVMContext 同类型（已验证形状一致），
        // LLVMSetOperand 更新两条 Use 链；仅在启用 refinement 时对 ICmp 清除 samesign 标志。
        unsafe {
            LLVMSetOperand(raw, 0, enc0);
            LLVMSetOperand(raw, 1, enc1);
            if refine_same_sign {
                LLVMSetICmpSameSign(raw, 0);
            }
        }
        self.modified = true;
        self.rewrites += 1;
    }

    fn process_instruction(&mut self, raw: LLVMValueRef) {
        // SAFETY: raw 是当前函数内存活的非空指令；LLVMGetInstructionOpcode 只读返回 opcode。
        let opcode = unsafe { LLVMGetInstructionOpcode(raw) };
        if opcode == LLVMOpcode::LLVMPHI {
            return;
        }
        if opcode == LLVMOpcode::LLVMICmp {
            self.process_icmp(raw);
            return;
        }
        if self.non_icmp_rewrites >= self.cfg.max_replaced_insts {
            self.decode_operands_boundary(raw);
            return;
        }
        let result_info = int_shape(raw);
        if let Some(shape) = result_info
            && is_eligible_width(shape.elem_width)
        {
            let width = shape.elem_width;
            let eligible_op = matches!(
                opcode,
                LLVMOpcode::LLVMAdd
                    | LLVMOpcode::LLVMSub
                    | LLVMOpcode::LLVMMul
                    | LLVMOpcode::LLVMShl
                    | LLVMOpcode::LLVMTrunc
                    | LLVMOpcode::LLVMSelect
                    | LLVMOpcode::LLVMXor
            );
            let has_checked_flags = matches!(
                opcode,
                LLVMOpcode::LLVMAdd
                    | LLVMOpcode::LLVMSub
                    | LLVMOpcode::LLVMMul
                    | LLVMOpcode::LLVMShl
                    | LLVMOpcode::LLVMTrunc
            ) && has_overflow_flags(raw);
            let flags_block = has_checked_flags && !self.cfg.poison_refinement_enabled;
            if eligible_op && pct_hit(self.cfg.encode_pct) && !flags_block {
                let changed = match opcode {
                    LLVMOpcode::LLVMAdd => self.rewrite_add_sub(raw, width, false),
                    LLVMOpcode::LLVMSub => self.rewrite_add_sub(raw, width, true),
                    LLVMOpcode::LLVMMul => self.rewrite_mul(raw, width),
                    LLVMOpcode::LLVMShl => {
                        // SAFETY: raw 是当前函数内存活的 Shl 指令，索引 1 为移位量操作数；LLVMGetOperand 只读取出该值。
                        let op1 = unsafe { LLVMGetOperand(raw, 1) };
                        let shift = constant_int_value(op1, width);
                        match shift {
                            Some(shift) if shift < u128::from(width) => {
                                let shift = shift as u32;
                                let coeff = (1u128 << shift) & width_mask(width);
                                // SAFETY: raw 是当前函数内存活的 Shl 指令，索引 0 为被移位值操作数；LLVMGetOperand 只读取出该值。
                                let op0 = unsafe { LLVMGetOperand(raw, 0) };
                                let Some(shape0) = int_shape(op0) else {
                                    return self.decode_operands_boundary(raw);
                                };
                                if shape0.elem_width != width
                                    || shape0.lanes != shape.lanes
                                    || is_constant(op0)
                                {
                                    false
                                } else {
                                    self.rewrite_mul_const(raw, width, op0, coeff)
                                }
                            }
                            _ => false,
                        }
                    }
                    LLVMOpcode::LLVMTrunc => self.rewrite_trunc(raw, width),
                    LLVMOpcode::LLVMSelect => self.rewrite_select(raw, width),
                    LLVMOpcode::LLVMXor => {
                        // SAFETY: raw 是当前函数内存活的 Xor 指令，索引 0 为有效操作数；LLVMGetOperand 只读取出该值。
                        let op0 = unsafe { LLVMGetOperand(raw, 0) };
                        // SAFETY: raw 是当前函数内存活的 Xor 指令，索引 1 为有效操作数；LLVMGetOperand 只读取出该值。
                        let op1 = unsafe { LLVMGetOperand(raw, 1) };
                        let all_ones = width_mask(width);
                        if constant_int_value(op0, width) == Some(all_ones) {
                            self.rewrite_not(raw, width, op1)
                        } else if constant_int_value(op1, width) == Some(all_ones) {
                            self.rewrite_not(raw, width, op0)
                        } else {
                            false
                        }
                    }
                    _ => false,
                };
                if changed {
                    return;
                }
            }
        }
        self.decode_operands_boundary(raw);
    }

    /// 判断 PHI 是否可安全进入编码域：块非边界、形状可编码，且每条入边都能在
    /// 前驱终结符前完成重编码（常量必须可折叠、值不能来自不透明块或终结符结果）。
    fn plan_phi(&mut self, phi: LLVMValueRef) -> Option<(AffineKey, u32)> {
        // SAFETY: phi 是当前函数内存活的 PHI 指令；LLVMGetInstructionParent 只读返回所属基本块（空指针留待调用方判空）。
        let parent = unsafe { LLVMGetInstructionParent(phi) };
        if parent.is_null() || self.boundary_blocks.contains(&(parent as usize)) {
            return None;
        }
        let shape = int_shape(phi)?;
        if !is_eligible_width(shape.elem_width) {
            return None;
        }
        // SAFETY: phi 是当前函数内存活的 PHI 指令；LLVMCountIncoming 只读返回入边数量。
        let count = unsafe { LLVMCountIncoming(phi) };
        if count == 0 {
            return None;
        }
        for idx in 0..count {
            // SAFETY: phi 是存活 PHI 且 idx < count；LLVMGetIncomingValue 只读取得对应入边值。
            let value = unsafe { LLVMGetIncomingValue(phi, idx) };
            // SAFETY: phi 是存活 PHI 且 idx < count；LLVMGetIncomingBlock 只读取得对应前驱基本块。
            let pred = unsafe { LLVMGetIncomingBlock(phi, idx) };
            if value.is_null() || pred.is_null() {
                return None;
            }
            // SAFETY: pred 已判非空且是当前函数内存活的基本块；LLVMGetBasicBlockTerminator 只读返回其终结指令或空指针。
            let term = unsafe { LLVMGetBasicBlockTerminator(pred) };
            if term.is_null()
                // SAFETY: term 已判非空且来自 pred 的终结指令；LLVMGetInstructionOpcode 只读返回 opcode。
                || unsafe { LLVMGetInstructionOpcode(term) } == LLVMOpcode::LLVMCatchSwitch
            {
                return None;
            }
            if is_constant(value) {
                // undef/poison/非 splat 向量常量无法在编码域中表示。
                constant_int_value(value, shape.elem_width)?;
                continue;
            }
            if self.in_opaque_block(value) {
                return None;
            }
            // invoke/callbr 结果只能在终结符之后使用，无法在边上编码。
            // SAFETY: value 已判非空且 is_instruction 为真，是当前函数内存活指令；LLVMGetNextInstruction 只读返回同块后继或空指针。
            if is_instruction(value) && unsafe { LLVMGetNextInstruction(value) }.is_null() {
                return None;
            }
        }
        let key = AffineKey::random(shape.elem_width);
        self.encoded.insert(raw_key(phi), key);
        Some((key, shape.elem_width))
    }

    /// 把已登记为编码值的 PHI 的全部入边统一到自身密钥。
    fn fix_phi_incoming_encoded(&mut self, phi: LLVMValueRef, key: AffineKey, width: u32) {
        // SAFETY: phi 是当前函数内存活的 PHI 指令；LLVMCountIncoming 只读返回入边数量。
        let count = unsafe { LLVMCountIncoming(phi) };
        for idx in 0..count {
            // SAFETY: phi 是存活 PHI 且 idx < count；LLVMGetIncomingValue 只读取得对应入边值。
            let value = unsafe { LLVMGetIncomingValue(phi, idx) };
            if value.is_null() {
                continue;
            }
            // SAFETY: phi 是存活 PHI 且 idx < count；LLVMGetIncomingBlock 只读取得对应前驱基本块。
            let pred = unsafe { LLVMGetIncomingBlock(phi, idx) };
            let fallback = if pred.is_null() {
                std::ptr::null_mut()
            } else {
                // SAFETY: 进入此分支时 pred 已判非空且来自 phi 入边；LLVMGetBasicBlockTerminator 只读返回其终结指令或空指针。
                unsafe { LLVMGetBasicBlockTerminator(pred) }
            };
            let Some(enc) = self.value_in_key(value, width, key, fallback) else {
                continue;
            };
            if enc != value {
                // SAFETY: phi 是当前函数内存活的 PHI 且 idx < count，enc 与原入边值同 LLVMContext 同类型；LLVMSetOperand 仅更新对应入边值 Use 链。
                unsafe { LLVMSetOperand(phi, idx, enc) };
                self.modified = true;
            }
        }
    }

    fn fix_phi_incoming(&mut self, phis: &[LLVMValueRef]) {
        for &phi in phis {
            // SAFETY: phi 是当前函数内存活的 PHI 指令；入边数读取及 idx < count 范围内的值与块查询均为只读，pred 判空后才查询其终结符；
            // plain 与原入边同 LLVMContext 同类型，LLVMSetOperand 仅更新对应入边值 Use 链。
            unsafe {
                let count = LLVMCountIncoming(phi);
                for idx in 0..count {
                    let value = LLVMGetIncomingValue(phi, idx);
                    if value.is_null() || !self.encoded.contains_key(&raw_key(value)) {
                        continue;
                    }
                    let pred = LLVMGetIncomingBlock(phi, idx);
                    let fallback = if pred.is_null() {
                        std::ptr::null_mut()
                    } else {
                        LLVMGetBasicBlockTerminator(pred)
                    };
                    let Some(plain) = self.ensure_plain_raw(value, fallback) else {
                        continue;
                    };
                    if plain != value {
                        LLVMSetOperand(phi, idx, plain);
                        self.modified = true;
                    }
                }
            }
        }
    }
}

fn rewrite_function<'ctx>(
    func: FunctionValue<'ctx>,
    cfg: &AffineEncodingConfig,
    builder: &Builder<'ctx>,
) -> (bool, usize) {
    let reachable = reachable_blocks(func);
    let blocks = compute_rpo(func);
    // 边界块：EH pad/token、musttail/受限终结符、operand bundle 与不可达块。
    // 这些块内原指令不主动改写、不建立 PHI 编码域；opaque 源块中的值永不编码，
    // 普通边界块中的非 opaque 值可按定义后锚点被消费块带入编码域。
    let mut boundary_blocks: FxHashSet<usize> = FxHashSet::default();
    let mut opaque_source_blocks: FxHashSet<usize> = FxHashSet::default();
    for bb in func.get_basic_blocks() {
        let key = bb.as_mut_ptr() as usize;
        let unreachable = !reachable.contains(&key);
        let pad_or_token = is_landing_pad_block(bb) || block_has_token(bb);
        if unreachable || pad_or_token || block_is_blocked(bb) || block_has_operand_bundle(bb) {
            boundary_blocks.insert(key);
        }
        if unreachable || pad_or_token {
            opaque_source_blocks.insert(key);
        }
    }

    let mut original_insts: Vec<LLVMValueRef> = Vec::new();
    let mut phi_insts: Vec<LLVMValueRef> = Vec::new();
    for bb in &blocks {
        if !boundary_blocks.contains(&(bb.as_mut_ptr() as usize)) {
            for inst in bb.get_instructions() {
                let raw = inst.as_value_ref();
                // SAFETY: raw 来自当前函数基本块内迭代的存活指令；LLVMGetInstructionOpcode 只读返回其 opcode。
                if unsafe { LLVMGetInstructionOpcode(raw) } != LLVMOpcode::LLVMPHI {
                    original_insts.push(raw);
                }
            }
        }
    }
    // 收集全部块的 PHI，确保 incoming 经 fix_phi_incoming 同步解码/替换；
    // original_insts 只收非 PHI 指令。
    for bb in func.get_basic_blocks() {
        for inst in bb.get_instructions() {
            let raw = inst.as_value_ref();
            // SAFETY: raw 来自当前函数全部基本块内迭代的存活指令；LLVMGetInstructionOpcode 只读返回其 opcode。
            if unsafe { LLVMGetInstructionOpcode(raw) } == LLVMOpcode::LLVMPHI {
                phi_insts.push(raw);
            }
        }
    }
    if original_insts.is_empty() {
        return (false, 0);
    }

    let mut rewriter =
        FunctionRewriter::new(builder, func, cfg, boundary_blocks, opaque_source_blocks);
    // 先为可编码 PHI 预分配密钥并登记，普通指令随后按“PHI 已编码”处理；
    // 入边统一放在全部普通改写之后，此时各指令的最终密钥已确定；收尾时若入边值无法
    // 转换会保留原值并继续（调用方按前置条件保证可转换）。
    let mut encoded_phis: Vec<(LLVMValueRef, AffineKey, u32)> = Vec::new();
    let mut plain_phis: Vec<LLVMValueRef> = Vec::new();
    for &phi in &phi_insts {
        match rewriter.plan_phi(phi) {
            Some((key, width)) => encoded_phis.push((phi, key, width)),
            None => plain_phis.push(phi),
        }
    }
    for raw in original_insts {
        rewriter.process_instruction(raw);
    }
    // 边界块放在全部正常块之后处理，确保编码映射已完整建立；可达块按 RPO，
    // 不可达块按函数内块序，保证遍历顺序确定。
    let mut seen: FxHashSet<usize> = FxHashSet::default();
    for bb in blocks.iter().chain(func.get_basic_blocks().iter()) {
        let key = bb.as_mut_ptr() as usize;
        if !rewriter.boundary_blocks.contains(&key) || !seen.insert(key) {
            continue;
        }
        for inst in bb.get_instructions() {
            let raw = inst.as_value_ref();
            // SAFETY: raw 来自当前函数边界块内迭代的存活指令；LLVMGetInstructionOpcode 只读返回其 opcode。
            if unsafe { LLVMGetInstructionOpcode(raw) } != LLVMOpcode::LLVMPHI {
                rewriter.decode_operands_boundary(raw);
            }
        }
    }
    for (phi, key, width) in encoded_phis {
        rewriter.fix_phi_incoming_encoded(phi, key, width);
    }
    rewriter.fix_phi_incoming(&plain_phis);

    (rewriter.modified, rewriter.rewrites)
}

pub struct AffineEncodingPass;

impl ModulePass for AffineEncodingPass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.affine_encoding;
        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        let inkwell_module = module.as_inkwell();
        let m = &*inkwell_module;
        let ctx = m.get_context();
        let builder = ctx.create_builder();

        let mut eligible: Vec<(FunctionValue<'_>, String, AffineEncodingConfig)> = Vec::new();
        for func in m.get_functions() {
            let func_name = func.get_name().to_string_lossy().into_owned();
            if should_skip_function(tag, func, &func_name) {
                continue;
            }
            let inst_count: usize = func
                .get_basic_blocks()
                .iter()
                .map(|bb| bb.get_instructions().count())
                .sum();
            let explicit_cfg = match CONFIG
                .target_func
                .decide_symbol(&FuncSymbol::new(&func_name), RULE_NAME)
            {
                TargetDecision::Skip => continue,
                TargetDecision::Explicit { config } => Some(
                    config
                        .and_then(PassRule::as_affine_encoding)
                        .map_or_else(|| cfg.clone(), |rule| rule.resolve(cfg)),
                ),
                TargetDecision::Abstain => None,
            };
            let skip_limit = explicit_cfg
                .as_ref()
                .map_or(cfg.skip_total_insts, |resolved| resolved.skip_total_insts);
            if inst_count > skip_limit {
                pdebug!(
                    tag,
                    "函数 {} 跳过: 指令总数 {} 超过上限 {}",
                    func_name,
                    inst_count,
                    skip_limit
                );
                continue;
            }
            let effective_cfg = match explicit_cfg {
                Some(resolved) => resolved,
                None => {
                    if !pct_hit(cfg.other_pct) {
                        pdebug!(
                            tag,
                            "函数 {} 跳过: 未命中随机混淆概率 (当前配置 other_pct={}%)",
                            func_name,
                            cfg.other_pct
                        );
                        continue;
                    }
                    cfg.clone()
                }
            };
            eligible.push((func, func_name, effective_cfg));
        }

        if eligible.is_empty() {
            pdebug!(tag, module, "当前模块没有可处理的函数。");
            return PreservedAnalyses::All;
        }

        let mut any_modified = false;
        let mut modified_functions = 0usize;
        let mut total_rewrites = 0usize;
        for (func, func_name, effective_cfg) in eligible {
            let (modified, rewrites) = rewrite_function(func, &effective_cfg, &builder);
            if modified {
                any_modified = true;
            }
            if rewrites > 0 {
                pinfo!(
                    tag,
                    module,
                    "函数 {} 完成仿射编码: {} 条指令进入编码域",
                    func_name,
                    rewrites
                );
                modified_functions += 1;
                total_rewrites += rewrites;
            } else {
                pdebug!(tag, module, "函数 {} 未发生仿射编码", func_name);
            }
        }

        if any_modified {
            pinfo!(
                tag,
                module,
                "仿射编码完成: {} 个函数, {} 条指令进入编码域",
                modified_functions,
                total_rewrites
            );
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
    fn replacement_key_mapping_never_overwrites_existing_entry() {
        let k1 = AffineKey::new(1, 1, 32);
        let k2 = AffineKey::new(3, 2, 32);
        let existing = 0x100usize;
        let old = 0x200usize;
        let copy = 0x300usize;
        let mut encoded = FxHashMap::default();
        encoded.insert(existing, k1);
        encoded.insert(old, k1);

        assert!(encoded_key_conflicts(&encoded, existing, k2));
        assert!(!encoded_key_conflicts(&encoded, existing, k1));
        assert!(!encoded_key_conflicts(&encoded, copy, k2));

        // 冲突时调用方先复制独立 SSA 值，再在原值映射保留的前提下绑定新密钥。
        bind_replacement_key(&mut encoded, old, copy, k2);
        assert_eq!(encoded.get(&existing), Some(&k1));
        assert_eq!(encoded.get(&copy), Some(&k2));
        assert!(!encoded.contains_key(&old));
    }
}
