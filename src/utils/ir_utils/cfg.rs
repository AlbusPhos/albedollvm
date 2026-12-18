// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/cfg.rs

//! 控制流 Pass 共享的函数 / 基本块门控原语。

use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::basic_block::BasicBlock;
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue};
use llvm_pass::llvm_sys::core::{
    LLVMGetInstructionOpcode, LLVMGetTailCallKind, LLVMGetTypeKind, LLVMTypeOf,
};
use llvm_pass::llvm_sys::{LLVMOpcode, LLVMTailCallKind, LLVMTypeKind};

pub(crate) fn function_has_enum_attribute(func: FunctionValue<'_>, name: &str) -> bool {
    let kind = Attribute::get_named_enum_kind_id(name);
    func.get_enum_attribute(AttributeLoc::Function, kind)
        .is_some()
}

/// 块首条指令是否为 `landingpad`（EH pad 块）。
pub(crate) fn is_landing_pad_block(bb: BasicBlock<'_>) -> bool {
    matches!(
        // SAFETY: get_first_instruction 返回块内仍存活的指令（若有）。
        bb.get_first_instruction()
            .map(|inst| unsafe { LLVMGetInstructionOpcode(inst.as_value_ref()) }),
        Some(LLVMOpcode::LLVMLandingPad)
    )
}

/// 块内是否含 token 型指令（典型为 WinEH funclet：catchpad/cleanuppad 等）。
pub(crate) fn block_has_token(bb: BasicBlock<'_>) -> bool {
    bb.get_instructions().any(|inst| {
        // SAFETY: inst 是块内存活指令。
        let kind = unsafe { LLVMGetTypeKind(LLVMTypeOf(inst.as_value_ref())) };
        kind == LLVMTypeKind::LLVMTokenTypeKind
    })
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
        // SAFETY: inst 是块内存活指令。
        let kind = unsafe { LLVMGetTypeKind(LLVMTypeOf(inst_ref)) };
        if kind == LLVMTypeKind::LLVMTokenTypeKind {
            return true;
        }
        // SAFETY: 同上；musttail 要求调用后紧跟 ret，改写块内指令可能破坏该相邻关系。
        if unsafe { LLVMGetInstructionOpcode(inst_ref) } == LLVMOpcode::LLVMCall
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
