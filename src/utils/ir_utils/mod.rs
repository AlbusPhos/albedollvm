// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/mod.rs

//! LLVM IR 基础设施：`link`（模块链接与 GUID）、`rewrite`（IR 改写原语）、
//! `rs2ir`（Rust → LLVM IR 编译）、`stubs`（Pass 专用运行期桩源码生成）。
//! 子模块私有，跨 Pass API 从本模块根导出。

mod link;
mod llvm_raw;
mod rewrite;
mod rs2ir;
mod stubs;

pub(crate) use link::{LinkOptions, link_ir_to_module};

pub(crate) use rewrite::{
    FuncletCache, build_funclet_call, collect_const_expr_users, for_each_user,
    get_phi_incoming_terminator, is_non_insertable_eh_opcode, materialize_const_expr_with_leaf,
    peel_constant_expr_users, replace_instruction_operand,
};

pub(crate) use rs2ir::{mem_builtins_ir, to_ir};

pub(crate) use stubs::{
    BbsPredicateTier, CffHelperSymbols, CffRngFamily, PREDICATES, ResolveFailure,
    anti_disassembly_markers_ir, cff_helper_ir, predicates_ir, resolve_sym_multi, slice2fn,
};
