// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/mod.rs

//! LLVM IR 基础设施：`link`（模块链接与 GUID）、`rewrite`（IR 改写原语）、
//! `rs2ir`（Rust → LLVM IR 编译）。子模块私有，跨 Pass API 从本模块根导出。

mod link;
mod rewrite;
mod rs2ir;

pub(crate) use link::{LinkedIrReport, link_ir_to_module};

pub(crate) use rewrite::{
    FuncletCache, MAX_CONST_EXPR_DEPTH, build_funclet_call, for_each_user,
    get_or_build_funclet_map, get_phi_incoming_terminator, is_non_insertable_eh_opcode,
    materialize_const_expr_with_leaf, peel_constant_expr_users, replace_instruction_operand,
};

pub(crate) use rs2ir::{
    BBS_PREDICATES, BbsPredicateSpec, BbsPredicateTier, ObfElement, bbs_predicates_ir,
    mem_builtins_ir, resolve_sym_multi, slice2fn, to_ir,
};
