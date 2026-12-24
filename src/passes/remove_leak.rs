// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/remove_leak.rs

//! 字符串常量擦除：递归遍历全局初始化器与指令内联常量树，按规则擦除 i8
//! 字节串、含 0 码元且 ASCII 可映射的 16/32/64 位宽字符序列中的敏感内容。
//! 配置见 `[remove_leak]` 与 `docs/passes/remove_leak.md`；元数据（`source_filename`、
//! `MDString`、debug info）不在本 Pass 的改写范围。

use lib_unknown::rand::core::fill_bytes;
use llvm_pass::inkwell::values::AsValueRef;
use llvm_pass::llvm_sys::LLVMTypeKind;
use llvm_pass::llvm_sys::core::{
    LLVMConstArray2, LLVMConstInt, LLVMConstIntGetZExtValue, LLVMConstNamedStruct,
    LLVMConstStringInContext2, LLVMConstStructInContext, LLVMConstVector,
    LLVMCountStructElementTypes, LLVMGetAggregateElement, LLVMGetArrayLength2, LLVMGetElementType,
    LLVMGetInitializer, LLVMGetIntTypeWidth, LLVMGetModuleContext, LLVMGetNumOperands,
    LLVMGetOperand, LLVMGetStructName, LLVMGetTypeKind, LLVMGetVectorSize, LLVMIsAConstant,
    LLVMIsAConstantAggregateZero, LLVMIsAConstantInt, LLVMIsAUndefValue, LLVMIsPackedStruct,
    LLVMSetInitializer, LLVMSetOperand, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::{LLVMContextRef, LLVMTypeRef, LLVMValueRef};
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
            let mut match_end = found.end();

            if match_pos == match_end {
                search_offset = match_pos.saturating_add(1);
                continue;
            }

            if !rule.match_len_in_range(match_end - match_pos) {
                // 贪婪尾部可能让同一起点的匹配超出 max_len；在截断窗口内重匹配，
                // 若能得到仍从起点开始且落在区间内的更短匹配则采用，否则前移一位
                // 继续寻找（允许与本次被拒匹配重叠）。
                let shorter = rule
                    .max_len
                    .and_then(|max_len| rule.find_prefix_within(current_bytes, match_pos, max_len))
                    .filter(|&(start, end)| rule.match_len_in_range(end - start));
                match shorter {
                    Some((_, end)) => match_end = end,
                    None => {
                        search_offset = match_pos.saturating_add(1);
                        continue;
                    }
                }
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

            // 配置了 max_len 的规则允许重叠匹配：从起点后一位继续，保证偏移严格
            // 递增而终止；无上限的规则保持跳过错开匹配的整段已擦除区间，避免对
            // 宽泛短正则（如 `[a-z]{5}`）产生二次方级重扫描。
            search_offset = if rule.max_len.is_some() {
                match_pos.saturating_add(1)
            } else {
                match_end
            };
        }
    }

    if modified {
        Some(scratch_buf.as_slice())
    } else {
        None
    }
}

/// 聚合常量（数组 / 结构体 / 向量）的元素个数；非聚合返回 0。
///
/// # Safety
/// `ty` 必须是当前存活 `LLVMContext` 中有效的类型引用，且 `ty_kind` 与 `ty` 的
/// 实际类型类别一致；函数只读查询元素数量，不修改 LLVM 状态或常量池。
#[inline]
unsafe fn aggregate_len(ty: LLVMTypeRef, ty_kind: LLVMTypeKind) -> usize {
    // SAFETY: 调用方保证 ty 属于当前存活上下文且类别与 ty_kind 匹配；按类别只读查询长度。
    unsafe {
        match ty_kind {
            LLVMTypeKind::LLVMArrayTypeKind => LLVMGetArrayLength2(ty) as usize,
            LLVMTypeKind::LLVMVectorTypeKind | LLVMTypeKind::LLVMScalableVectorTypeKind => {
                LLVMGetVectorSize(ty) as usize
            }
            LLVMTypeKind::LLVMStructTypeKind => LLVMCountStructElementTypes(ty) as usize,
            _ => 0,
        }
    }
}

/// 用给定元素重建同类型聚合常量。
///
/// # Safety
/// `ctx_ref` 必须是存活上下文，`ty` 必须是同一上下文中的有效聚合类型且 `ty_kind`
/// 与之一致；`elems` 中各值必须属于同一上下文并与 `ty` 的元素类型匹配，指针与长度
/// 一致。返回的新常量归该上下文所有，调用方不得修改或释放旧常量。
unsafe fn rebuild_aggregate(
    ctx_ref: LLVMContextRef,
    ty: LLVMTypeRef,
    ty_kind: LLVMTypeKind,
    mut elems: Vec<LLVMValueRef>,
) -> LLVMValueRef {
    // SAFETY: ctx_ref/ty 属于同一存活上下文，elems 元素数与指针匹配且类型一致；
    // 仅通过常量池构造新常量，不改写原常量或唯一化表。
    unsafe {
        match ty_kind {
            LLVMTypeKind::LLVMArrayTypeKind => LLVMConstArray2(
                LLVMGetElementType(ty),
                elems.as_mut_ptr(),
                elems.len() as u64,
            ),
            LLVMTypeKind::LLVMStructTypeKind => {
                let name = LLVMGetStructName(ty);
                // LLVMConstStructInContext 只造匿名结构体。名字非空时必须用
                // LLVMConstNamedStruct，否则初始化器类型与全局类型不一致。
                if !name.is_null() && *name != 0 {
                    LLVMConstNamedStruct(ty, elems.as_mut_ptr(), elems.len() as std::ffi::c_uint)
                } else {
                    LLVMConstStructInContext(
                        ctx_ref,
                        elems.as_mut_ptr(),
                        elems.len() as std::ffi::c_uint,
                        LLVMIsPackedStruct(ty),
                    )
                }
            }
            // 可扩展向量不能用 LLVMConstVector 重建。LLVMGetAggregateElement 为空时
            // 调用方已放弃该子树，保持该行为，这里不会被可扩展向量走到。
            LLVMTypeKind::LLVMVectorTypeKind | LLVMTypeKind::LLVMScalableVectorTypeKind => {
                LLVMConstVector(elems.as_mut_ptr(), elems.len() as std::ffi::c_uint)
            }
            _ => std::ptr::null_mut(),
        }
    }
}

/// 写回前核对类型。空指针或类型漂移时拒绝，避免写入触发初始化器类型断言。
fn replacement_type_matches(new_ref: LLVMValueRef, old_ref: LLVMValueRef) -> bool {
    if new_ref.is_null() || old_ref.is_null() {
        return false;
    }
    // SAFETY: 两者均非空，且同属当前模块上下文；LLVMTypeOf 只读类型指针，不改常量池。
    unsafe { LLVMTypeOf(new_ref) == LLVMTypeOf(old_ref) }
}

/// 递归擦除常量子树中的敏感字节；返回 `Some(新常量)` 表示子树发生变化。
///
/// - i8 数组 / 向量按字节串擦除，数组保持 `ConstantDataArray` 形态；
/// - 16/32/64 位整数聚合仅当序列含 0 码元且所有元素高字节为 0 时按低字节擦除；
///   没有 NUL 整段跳过，不按“全体 <= 255”擦除；非 ASCII 元素也不按宽字符串擦除；
/// - 结构体 / 嵌套数组 / 向量逐元素递归，仅在子元素变化时重建。具名结构体保持原类型。
///
/// # Safety
/// `ctx_ref` 必须是存活上下文，`value` 必须是同一上下文中仍存活的常量值；
/// `scratch_buf`/`module` 在递归期间保持存活，返回的新常量与原值属于同一上下文，
/// 函数只读原常量树并通过常量池构造替代常量，不修改旧常量。
unsafe fn scrub_constant(
    ctx_ref: LLVMContextRef,
    value: LLVMValueRef,
    cfg: &RemoveLeakConfig,
    scratch_buf: &mut Vec<u8>,
    tag: &str,
    module: &ModuleRef<'_>,
) -> Option<LLVMValueRef> {
    // SAFETY: 调用方保证 ctx_ref 与 value 同属存活上下文且 value 为有效常量；
    // 递归只读原子树并新建常量，不改写原常量或唯一化表。
    unsafe {
        let ty = LLVMTypeOf(value);
        if ty.is_null() {
            return None;
        }
        // zeroinitializer / undef 没有可读的字节内容，保持原样（文档契约）。
        if !LLVMIsAConstantAggregateZero(value).is_null() || !LLVMIsAUndefValue(value).is_null() {
            return None;
        }
        let ty_kind = LLVMGetTypeKind(ty);
        let is_seq = matches!(
            ty_kind,
            LLVMTypeKind::LLVMArrayTypeKind
                | LLVMTypeKind::LLVMVectorTypeKind
                | LLVMTypeKind::LLVMScalableVectorTypeKind
        );
        let elem_ty = if is_seq {
            LLVMGetElementType(ty)
        } else {
            std::ptr::null_mut()
        };

        // 1. i8 字节序列：直接按字节串擦除。
        if !elem_ty.is_null()
            && LLVMGetTypeKind(elem_ty) == LLVMTypeKind::LLVMIntegerTypeKind
            && LLVMGetIntTypeWidth(elem_ty) == 8
        {
            let count = aggregate_len(ty, ty_kind);
            let mut elems = Vec::with_capacity(count);
            let mut bytes = Vec::with_capacity(count);
            let mut all_int = true;
            for idx in 0..count {
                let elem = LLVMGetAggregateElement(value, idx as std::ffi::c_uint);
                if elem.is_null() || LLVMIsAConstantInt(elem).is_null() {
                    all_int = false;
                    break;
                }
                elems.push(elem);
                bytes.push(LLVMConstIntGetZExtValue(elem) as u8);
            }
            if all_int {
                let scrubbed = scrub_bytes(&bytes, scratch_buf, cfg, tag, module)?;
                let new_elems: Vec<LLVMValueRef> = scrubbed
                    .iter()
                    .map(|&b| LLVMConstInt(elem_ty, u64::from(b), 0))
                    .collect();
                return if ty_kind == LLVMTypeKind::LLVMArrayTypeKind {
                    // 保持 ConstantDataArray 形态，避免初始化器打印形态从 c"..." 变为 [i8 ...]。
                    Some(LLVMConstStringInContext2(
                        ctx_ref,
                        scrubbed.as_ptr() as *const std::ffi::c_char,
                        scrubbed.len(),
                        1,
                    ))
                } else {
                    Some(rebuild_aggregate(ctx_ref, ty, ty_kind, new_elems))
                };
            }
        }

        // 2. 宽字符序列（UTF-16/32 等）：整段可映射为 ASCII 且含 0 码元才按低字节擦除。
        //    没有 NUL 不是 C 宽字符串，整段跳过，不能退回“全体 <= 255 就擦”。
        if !elem_ty.is_null() && LLVMGetTypeKind(elem_ty) == LLVMTypeKind::LLVMIntegerTypeKind {
            let width = LLVMGetIntTypeWidth(elem_ty);
            if matches!(width, 16 | 32 | 64) {
                let count = aggregate_len(ty, ty_kind);
                let mut low_bytes = Vec::with_capacity(count);
                let mut ascii_only = true;
                let mut has_nul = false;
                for idx in 0..count {
                    let elem = LLVMGetAggregateElement(value, idx as std::ffi::c_uint);
                    if elem.is_null() || LLVMIsAConstantInt(elem).is_null() {
                        ascii_only = false;
                        break;
                    }
                    let v = LLVMConstIntGetZExtValue(elem);
                    if v > 0xFF {
                        ascii_only = false;
                        break;
                    }
                    if v == 0 {
                        has_nul = true;
                    }
                    low_bytes.push(v as u8);
                }
                if ascii_only {
                    if !has_nul {
                        return None;
                    }
                    let scrubbed = scrub_bytes(&low_bytes, scratch_buf, cfg, tag, module)?;
                    let new_elems: Vec<LLVMValueRef> = scrubbed
                        .iter()
                        .map(|&b| LLVMConstInt(elem_ty, u64::from(b), 0))
                        .collect();
                    return Some(rebuild_aggregate(ctx_ref, ty, ty_kind, new_elems));
                }
            }
        }

        // 3. 其它聚合：逐元素递归，仅在子元素变化时重建。
        if matches!(
            ty_kind,
            LLVMTypeKind::LLVMArrayTypeKind
                | LLVMTypeKind::LLVMStructTypeKind
                | LLVMTypeKind::LLVMVectorTypeKind
                | LLVMTypeKind::LLVMScalableVectorTypeKind
        ) {
            let count = aggregate_len(ty, ty_kind);
            let mut new_elems = Vec::with_capacity(count);
            let mut changed = false;
            for idx in 0..count {
                let elem = LLVMGetAggregateElement(value, idx as std::ffi::c_uint);
                if elem.is_null() {
                    // 可扩展向量无法按固定下标取元素。放弃整段，不要强行 LLVMConstVector。
                    return None;
                }
                match scrub_constant(ctx_ref, elem, cfg, scratch_buf, tag, module) {
                    Some(new_elem) => {
                        new_elems.push(new_elem);
                        changed = true;
                    }
                    None => new_elems.push(elem),
                }
            }
            if changed {
                return Some(rebuild_aggregate(ctx_ref, ty, ty_kind, new_elems));
            }
        }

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
        // SAFETY: inkwell_module 是当前 Pass 持有的存活模块；只读获取其上下文指针。
        let ctx_ref = unsafe { LLVMGetModuleContext(inkwell_module.as_mut_ptr()) };

        let mut scratch_buf = Vec::with_capacity(256);
        let mut scrubbed_globals = 0usize;
        let mut scrubbed_operands = 0usize;

        for global in inkwell_module.get_globals() {
            let global_ref = global.as_value_ref();
            // 直接使用裸 API：inkwell 的 get_initializer 会用 BasicValueEnum::new
            // 转换，遇到 token / target ext 等非基本类型初始化器会 panic。
            // SAFETY: global_ref 是当前模块中的存活全局量；读取其初始化器只读。
            let initializer = unsafe { LLVMGetInitializer(global_ref) };
            if initializer.is_null() {
                continue;
            }
            // SAFETY: initializer 是当前模块全局初始化器持有的存活常量值；
            // scrub_constant 只读原常量并通过常量池构造新常量，不改写旧常量。
            let rewritten =
                unsafe { scrub_constant(ctx_ref, initializer, cfg, &mut scratch_buf, tag, module) };
            if let Some(new_ref) = rewritten {
                if !replacement_type_matches(new_ref, initializer) {
                    pwarn!(
                        tag,
                        module,
                        "重建的全局初始化器类型与原类型不匹配，已跳过写入。"
                    );
                    continue;
                }
                // SAFETY: new_ref 由同一上下文常量池构造，且已核对与原初始化器类型相同。
                unsafe { LLVMSetInitializer(global_ref, new_ref) };
                scrubbed_globals += 1;
            }
        }

        // 指令操作数中的内联常量（如 `call void @f([N x i8] c"...")`）不在全局列表中，
        // 需要单独遍历指令并就地替换操作数。
        for func in inkwell_module.get_functions() {
            if func.count_basic_blocks() == 0 {
                continue;
            }
            for bb in func.get_basic_blocks() {
                for inst in bb.get_instructions() {
                    let inst_ref = inst.as_value_ref();
                    // 裸 API 遍历：inkwell 的操作数迭代器会对 token 等非基本类型
                    // 构造 BasicValueEnum 而 panic，这里只需常量判定。
                    // SAFETY: inst_ref 是当前块内的存活指令，索引在合法范围内。
                    let num_ops = unsafe { LLVMGetNumOperands(inst_ref) } as u32;
                    for idx in 0..num_ops {
                        // SAFETY: 同上；只读读取操作数。
                        let op_ref = unsafe { LLVMGetOperand(inst_ref, idx) };
                        if op_ref.is_null() {
                            continue;
                        }
                        // SAFETY: op_ref 是当前指令的存活操作数；只读判断常量类别。
                        if unsafe { LLVMIsAConstant(op_ref) }.is_null() {
                            continue;
                        }
                        // SAFETY: 同上；常量池新建值类型与原操作数一致，才写回操作数。
                        let rewritten = unsafe {
                            scrub_constant(ctx_ref, op_ref, cfg, &mut scratch_buf, tag, module)
                        };
                        if let Some(new_ref) = rewritten {
                            if !replacement_type_matches(new_ref, op_ref) {
                                pwarn!(
                                    tag,
                                    module,
                                    "重建的指令操作数类型与原类型不匹配，已跳过写入。"
                                );
                                continue;
                            }
                            // SAFETY: new_ref 与 op_ref 类型已核对相同，索引在合法范围内。
                            unsafe { LLVMSetOperand(inst_ref, idx, new_ref) };
                            scrubbed_operands += 1;
                        }
                    }
                }
            }
        }

        if scrubbed_globals > 0 || scrubbed_operands > 0 {
            pinfo!(
                tag,
                module,
                "已清理 {} 个敏感字符串常量。",
                scrubbed_globals
            );
            pdebug!(
                tag,
                module,
                "已清理 {} 处指令内联敏感常量。",
                scrubbed_operands
            );
            // 全局初始化器/指令操作数已改写，下游可能基于旧常量缓存分析结果，不能保留函数/全局分析。
            PreservedAnalyses::None
        } else {
            pdebug!(tag, module, "当前模块没有需要清理的字符串。");
            PreservedAnalyses::All
        }
    }
}
