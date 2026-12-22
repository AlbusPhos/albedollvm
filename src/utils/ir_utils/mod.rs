// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/mod.rs

//! LLVM IR 基础设施：`affine`（仿射编码原语）、`cfg`（函数 / 基本块门控）、
//! `entangle`（受守卫边与假块基础设施）、`link`（模块链接与 GUID）、`llvm_raw`（raw LLVM 封装）、
//! `rewrite`（IR 改写原语）、`rs2ir`（Rust → LLVM IR 编译）、`stubs`（Pass 专用运行期桩源码生成）。
//! 子模块私有，跨 Pass API 从本模块根导出。

mod affine;
mod cfg;
mod entangle;
mod link;
mod llvm_raw;
mod rewrite;
mod rs2ir;
mod stubs;

pub(crate) use affine::{
    AffineKey, MAX_AFFINE_BIT_WIDTH, mod_add, mod_inverse_odd, mod_mul, mod_neg, mod_sub,
    width_mask,
};

pub(crate) use cfg::{
    block_has_token, block_is_blocked, function_has_enum_attribute, instruction_has_token,
    is_blocking_terminator, is_landing_pad_block, strip_memory_effect_attributes,
};

pub(crate) use entangle::{
    BOGUS_BLOCK_PREFIX, GuardContext, build_clone_pool, build_twin_pool, create_scratch_global,
    create_state_global, create_trampoline, duplicate_phi_incoming_for_new_predecessor,
    insert_opaque_guarded_edge, insert_runtime_twin_edge, is_generated_bogus_block,
    link_predicates, pool_needs_scratch, replace_phi_predecessor,
};

pub(crate) use link::{LinkOptions, link_ir_to_module};

pub(crate) use llvm_raw::RawBuilder;

pub(crate) use rewrite::{
    FuncletCache, build_funclet_call, collect_const_expr_users, for_each_user,
    get_phi_incoming_terminator, is_non_insertable_eh_opcode, materialize_const_expr_with_leaf,
    replace_instruction_operand,
};

pub(crate) use rs2ir::{effective_target_triple as rs2ir_effective_target, mem_builtins_ir, to_ir};

pub(crate) use stubs::{
    CffHelperSymbols, CffRngFamily, OpaquePredicatePolarity, OpaquePredicateTier, PREDICATES,
    ResolveFailure, anti_disassembly_markers_ir, cff_helper_ir, predicates_ir, resolve_sym_multi,
    slice2fn,
};
