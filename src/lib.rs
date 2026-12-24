// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/lib.rs

//! Albedollvm LLVM 插件入口：初始化日志并注册各 Pass 管线解析回调（长名与短名）。

#![allow(unused)]

mod passes;
mod utils;

use crate::passes::{
    affine_encoding, anti_disassembly, basic_block_split, control_flow_entanglement,
    control_flow_flattening, mixed_boolean_arithmetic, remove_leak, resolve_declare,
    rust_remove_panic, slice_obfuscation,
};
use llvm_pass::*;

export_llvm_plugin! {
    register: |pb: &mut PassBuilder| {
        utils::logger::init_logger();
        pb.register_module_pipeline_parsing_callback(|name, mpm| match name {
            "remove_leak" | "rl" => {
                mpm.add_pass(remove_leak::RemoveLeakPass);
                true
            }
            "rust_remove_panic" | "rp" => {
                mpm.add_pass(rust_remove_panic::RustRemovePanicPass);
                mpm.add_adce();
                mpm.add_global_dce();
                true
            }
            "slice_obfuscation" | "so" => {
                mpm.add_pass(slice_obfuscation::SliceObfuscationPass);
                true
            }
            "resolve_declare" | "rd" => {
                mpm.add_pass(resolve_declare::ResolveDeclarePass);
                true
            }
            "basic_block_split" | "bbs" => {
                mpm.add_pass(basic_block_split::BasicBlockSplitPass);
                true
            }
            "control_flow_entanglement" | "cfe" => {
                mpm.add_pass(control_flow_entanglement::ControlFlowEntanglementPass);
                true
            }
            "control_flow_flattening" | "cff" => {
                mpm.add_pass(control_flow_flattening::ControlFlowFlatteningPass);
                true
            }
            "mixed_boolean_arithmetic" | "mba" => {
                mpm.add_pass(mixed_boolean_arithmetic::MixedBooleanArithmeticPass);
                true
            }
            "affine_encoding" | "ae" => {
                mpm.add_pass(affine_encoding::AffineEncodingPass);
                true
            }
            "anti_disassembly" | "ad" => {
                mpm.add_pass(anti_disassembly::AntiDisassemblyPass);
                mpm.add_always_inliner();
                mpm.add_global_dce();
                true
            }
            _ => false,
        });
    }
}
