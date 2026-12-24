// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/mod.rs

//! Pass 实现注册：各 `ModulePass` 实现与公共接口的模块声明。

pub mod affine_encoding;
pub mod anti_disassembly;
pub mod basic_block_split;
pub mod control_flow_entanglement;
pub mod control_flow_flattening;
pub mod mixed_boolean_arithmetic;
pub mod remove_leak;
pub mod resolve_declare;
pub mod rust_remove_panic;
pub mod slice_obfuscation;

#[cfg(test)]
mod tests {
    use super::*;
    use llvm_pass::ModulePass;

    #[test]
    fn module_pass_names_are_pascal_case() {
        assert_eq!(
            ModulePass::name(&affine_encoding::AffineEncodingPass),
            "AffineEncoding"
        );
        assert_eq!(
            ModulePass::name(&anti_disassembly::AntiDisassemblyPass),
            "AntiDisassembly"
        );
        assert_eq!(ModulePass::name(&remove_leak::RemoveLeakPass), "RemoveLeak");
        assert_eq!(
            ModulePass::name(&rust_remove_panic::RustRemovePanicPass),
            "RustRemovePanic"
        );
        assert_eq!(
            ModulePass::name(&slice_obfuscation::SliceObfuscationPass),
            "SliceObfuscation"
        );
        assert_eq!(
            ModulePass::name(&resolve_declare::ResolveDeclarePass),
            "ResolveDeclare"
        );
        assert_eq!(
            ModulePass::name(&basic_block_split::BasicBlockSplitPass),
            "BasicBlockSplit"
        );
        assert_eq!(
            ModulePass::name(&control_flow_entanglement::ControlFlowEntanglementPass),
            "ControlFlowEntanglement"
        );
        assert_eq!(
            ModulePass::name(&control_flow_flattening::ControlFlowFlatteningPass),
            "ControlFlowFlattening"
        );
        assert_eq!(
            ModulePass::name(&mixed_boolean_arithmetic::MixedBooleanArithmeticPass),
            "MixedBooleanArithmetic"
        );
    }
}
