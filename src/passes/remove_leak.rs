// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/remove_leak.rs

use lib_unknown::rand::core::fill_bytes;
use llvm_pass::inkwell::values::{AsValueRef, BasicValueEnum};
use llvm_pass::llvm_sys::core::LLVMIsAConstantDataArray;
use llvm_pass::{ModulePass, ModuleRef, PreservedAnalyses};

use crate::utils::conf::{CONFIG, remove_leak::RemoveLeakConfig};
use crate::*;

const PASS_NAME: &str = "RemoveLeak";

/// 写时拷贝原地擦除
fn scrub_bytes<'a>(
    raw_bytes: &[u8],
    scratch_buf: &'a mut Vec<u8>,
    cfg: &RemoveLeakConfig,
    tag: &str,
    module: &ModuleRef<'_>,
) -> Option<&'a [u8]> {
    if !cfg.might_match_any(raw_bytes) {
        return None;
    }

    let mut modified = false;

    for rule in &cfg.rules {
        let candidate: &[u8] = if modified {
            scratch_buf.as_slice()
        } else {
            raw_bytes
        };

        if !rule.might_match(candidate) {
            continue;
        }

        let mut search_offset = 0usize;
        loop {
            let current_bytes: &[u8] = if modified {
                scratch_buf.as_slice()
            } else {
                raw_bytes
            };

            if search_offset >= current_bytes.len() {
                break;
            }

            let Some(found) = rule.find_at(current_bytes, search_offset) else {
                break;
            };

            let match_pos = found.start();
            let match_end = found.end();

            if match_pos == match_end {
                search_offset = match_pos.saturating_add(1);
                continue;
            }

            let match_len = match_end - match_pos;
            if !rule.match_len_in_range(match_len) {
                // 长度不满足时前移一位继续寻找下一处匹配，避免漏掉更短的匹配。
                search_offset = match_pos.saturating_add(1);
                continue;
            }

            if !modified {
                scratch_buf.clear();
                scratch_buf.extend_from_slice(raw_bytes);
                modified = true;
            }

            // 日志属于诊断输出，禁止回显待擦除的原文（密钥/路径等敏感内容）。
            pdebug!(
                tag,
                module,
                "Found [{}] match at offset {}, length {}.",
                rule.name,
                match_pos,
                match_end - match_pos
            );

            let target = &mut scratch_buf[match_pos..match_end];
            // 自定义正则可能匹配到 NUL 终止符；先记录其位置，随机填充后恢复，
            // 避免破坏 C 字符串等依赖 NUL 终止的语义。
            let zero_positions: Vec<usize> = target
                .iter()
                .enumerate()
                .filter_map(|(i, &b)| (b == 0).then_some(i))
                .collect();
            fill_bytes(target);
            for byte in target.iter_mut() {
                *byte = b'a' + (*byte % 26);
            }
            for pos in zero_positions {
                target[pos] = 0;
            }

            search_offset = match_end;
        }
    }

    if modified {
        Some(scratch_buf.as_slice())
    } else {
        None
    }
}

pub struct RemoveLeakPass;

impl ModulePass for RemoveLeakPass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.remove_leak;

        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        if cfg.rules.is_empty() {
            pwarn!(tag, module, "没有可用的规则，跳过 pass。");
            return PreservedAnalyses::All;
        }

        let inkwell_module = module.as_inkwell();
        let m = &*inkwell_module;
        let context = m.get_context();

        let mut scratch_buf = Vec::with_capacity(256);
        let mut scrubbed_globals = 0usize;

        for global in m.get_globals() {
            let Some(BasicValueEnum::ArrayValue(array)) = global.get_initializer() else {
                continue;
            };

            // as_const_string 底层 LLVMGetAsString 要求 ConstantDataArray 且元素类型为 i8；
            // LLVMIsConstantString 对 zeroinitializer/undef 等也可能返回真，必须双重校验，
            // 否则取到无效字节会写出类型不匹配的初始化器或读取越界。
            if unsafe { LLVMIsAConstantDataArray(array.as_value_ref()).is_null() }
                || !array.is_const_string()
            {
                continue;
            }

            let Some(raw_bytes) = array.as_const_string() else {
                continue;
            };

            if let Some(scrubbed) = scrub_bytes(raw_bytes, &mut scratch_buf, cfg, tag, module) {
                let new_constant = context.const_string(scrubbed, false);
                global.set_initializer(&new_constant);
                scrubbed_globals += 1;
            }
        }

        if scrubbed_globals > 0 {
            pinfo!(
                tag,
                module,
                "已清理 {} 个敏感字符串常量。",
                scrubbed_globals
            );
            PreservedAnalyses::PreserveCFG
                .preserve::<CallGraphAnalysis>()
                .preserve::<GlobalsAA>()
                .preserve_function_analyses_proxy()
        } else {
            pdebug!(tag, module, "当前模块没有需要清理的字符串。");
            PreservedAnalyses::All
        }
    }
}
