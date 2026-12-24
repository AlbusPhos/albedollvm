// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/cfg.rs

//! 控制流 Pass 共享的函数 / 基本块门控原语。

use std::ffi::c_uint;

use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue, InstructionValue};
use llvm_pass::llvm_sys::core::{
    LLVMGetInstructionOpcode, LLVMGetNumOperands, LLVMGetOperand, LLVMGetTailCallKind,
    LLVMGetTypeKind, LLVMTypeOf,
};
use llvm_pass::llvm_sys::{LLVMOpcode, LLVMTailCallKind, LLVMTypeKind};

pub(crate) fn function_has_enum_attribute(func: FunctionValue<'_>, name: &str) -> bool {
    let kind = Attribute::get_named_enum_kind_id(name);
    func.get_enum_attribute(AttributeLoc::Function, kind)
        .is_some()
}

/// 会被注入内存访问 / helper 调用违反的函数级属性。
const MEMORY_EFFECT_FN_ATTRS: &[&str] = &[
    "memory",
    "readnone",
    "readonly",
    "writeonly",
    "argmemonly",
    "inaccessiblememonly",
    "inaccessiblemem_or_argmemonly",
    "speculatable",
    "willreturn",
    "nosync",
    "norecurse",
    "nocallback",
    "builtin",
];

/// 移除与注入的全局状态访问 / 谓词调用相矛盾的函数级属性。
pub(crate) fn strip_memory_effect_attributes(func: FunctionValue<'_>) {
    for &name in MEMORY_EFFECT_FN_ATTRS {
        let kind = Attribute::get_named_enum_kind_id(name);
        if kind != 0
            && func
                .get_enum_attribute(AttributeLoc::Function, kind)
                .is_some()
        {
            func.remove_enum_attribute(AttributeLoc::Function, kind);
        }
    }
}

/// 块内是否含 `landingpad`（EH pad 块）；PHI 可以位于 `landingpad` 之前。
pub(crate) fn is_landing_pad_block(bb: BasicBlock<'_>) -> bool {
    bb.get_instructions().any(|inst| {
        // SAFETY: inst 是块内存活指令。
        unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) == LLVMOpcode::LLVMLandingPad }
    })
}

/// 指令的结果或任意操作数是否为 token 类型（覆盖 funclet 内带 bundle 的调用、
/// `catchret`/`cleanupret` 等无 token 结果但消费 token 的指令）。
pub(crate) fn instruction_has_token(inst: InstructionValue<'_>) -> bool {
    let raw = inst.as_value_ref();
    // SAFETY: inst 是存活指令，操作数索引在合法范围内。
    unsafe {
        let ty = LLVMTypeOf(raw);
        if !ty.is_null() && LLVMGetTypeKind(ty) == LLVMTypeKind::LLVMTokenTypeKind {
            return true;
        }
        let num_ops = LLVMGetNumOperands(raw);
        for idx in 0..num_ops {
            let op = LLVMGetOperand(raw, idx as c_uint);
            if op.is_null() {
                continue;
            }
            let op_ty = LLVMTypeOf(op);
            if !op_ty.is_null() && LLVMGetTypeKind(op_ty) == LLVMTypeKind::LLVMTokenTypeKind {
                return true;
            }
        }
        false
    }
}

/// 块内是否含 token 型指令（典型为 WinEH funclet：catchpad/cleanuppad 等）。
pub(crate) fn block_has_token(bb: BasicBlock<'_>) -> bool {
    bb.get_instructions().any(instruction_has_token)
}

/// EH / 间接跳转终结符：所在块不能通过切分或守卫边改写。
pub(crate) fn is_blocking_terminator(opcode: LLVMOpcode) -> bool {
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

/// 单块是否被排除（token 型指令、`musttail` 调用或 EH/间接跳转终结符）。
pub(crate) fn block_is_blocked(bb: BasicBlock<'_>) -> bool {
    for inst in bb.get_instructions() {
        let inst_ref = inst.as_value_ref();
        if instruction_has_token(inst) {
            return true;
        }
        // musttail 要求调用后紧跟 ret，改写块内指令可能破坏该相邻关系。
        // SAFETY: inst_ref 是块内存活指令；只读查询 opcode。
        if unsafe { LLVMGetInstructionOpcode(inst_ref) } == LLVMOpcode::LLVMCall
            // SAFETY: 同一存活调用候选指令；只读查询尾调用类别。
            && unsafe { LLVMGetTailCallKind(inst_ref) }
                == LLVMTailCallKind::LLVMTailCallKindMustTail
        {
            return true;
        }
    }
    matches!(
        bb.get_terminator()
            // SAFETY: terminator 是块内仍存活的指令（若有）。
            .map(|t| unsafe { LLVMGetInstructionOpcode(t.as_value_ref()) }),
        Some(op) if is_blocking_terminator(op)
    )
}
