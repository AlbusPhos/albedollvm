// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/stubs/mod.rs

//! Pass 专用运行期桩源码生成器：模板渲染为纯字符串；`*_ir` 接口经
//! `rs2ir::compile_ir_unit` 编译，需要工具链与临时目录。

mod anti_disassembly;
mod cff;
mod literal;
mod obf_slice;
mod predicates;
mod sym_resolve;

use std::sync::atomic::{AtomicUsize, Ordering};

static SYMBOL_SEQ: AtomicUsize = AtomicUsize::new(0);

pub(super) fn next_symbol_seq() -> usize {
    SYMBOL_SEQ.fetch_add(1, Ordering::Relaxed)
}

pub(crate) use anti_disassembly::anti_disassembly_markers_ir;
pub(crate) use cff::{CffHelperSymbols, CffRngFamily, cff_helper_ir};
pub(crate) use obf_slice::slice2fn;
pub(crate) use predicates::{
    OpaquePredicatePolarity, OpaquePredicateTier, PREDICATES, predicates_ir,
};
pub(crate) use sym_resolve::{ResolveFailure, resolve_sym_multi};
