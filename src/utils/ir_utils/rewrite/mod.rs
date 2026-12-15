// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rewrite/mod.rs

//! 共用 IR 改写原语：Use 遍历、操作数替换、`ConstantExpr` 展开、PHI 前驱与 WinEH funclet 调用。

mod const_expr;
mod funclet;
mod operand;
mod phi;
mod use_list;

pub(crate) use const_expr::{
    collect_const_expr_users, materialize_const_expr_with_leaf, peel_constant_expr_users,
};
pub(crate) use funclet::{FuncletCache, build_funclet_call, is_non_insertable_eh_opcode};
pub(crate) use operand::replace_instruction_operand;
pub(crate) use phi::get_phi_incoming_terminator;
pub(crate) use use_list::for_each_user;
