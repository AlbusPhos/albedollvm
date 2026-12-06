// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// src/all_pass/resolve_declare.rs

use std::ffi::{CStr, c_char, c_uint};
use std::sync::OnceLock;

use lib_unknown::rand::core::random_range;
use llvm_pass::inkwell::module::Linkage;
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue, GlobalValue};
use llvm_pass::llvm_sys::comdat::LLVMGetComdat;
use llvm_pass::llvm_sys::core::{
    LLVMAddCallSiteAttribute, LLVMAppendBasicBlockInContext, LLVMBuildCall2, LLVMBuildRet,
    LLVMBuildRetVoid, LLVMCountIncoming, LLVMCountParams, LLVMCreateBuilderInContext,
    LLVMDeleteBasicBlock, LLVMDisposeBuilder, LLVMDisposeMessage, LLVMGetBasicBlockParent,
    LLVMGetCalledValue, LLVMGetDLLStorageClass, LLVMGetEntryBasicBlock,
    LLVMGetEnumAttributeAtIndex, LLVMGetEnumAttributeKindForName, LLVMGetFirstInstruction,
    LLVMGetFirstUse, LLVMGetFunctionCallConv, LLVMGetIncomingValue, LLVMGetInstructionOpcode,
    LLVMGetInstructionParent, LLVMGetLinkage, LLVMGetModuleContext, LLVMGetNextInstruction,
    LLVMGetNumOperands, LLVMGetOperand, LLVMGetParams, LLVMGetReturnType, LLVMGetSection,
    LLVMGetTypeKind, LLVMGetValueName2, LLVMGetVisibility, LLVMGlobalGetValueType,
    LLVMInstructionEraseFromParent, LLVMIsAFunction, LLVMIsAInstruction, LLVMIsFunctionVarArg,
    LLVMPositionBuilderAtEnd, LLVMPrintValueToString, LLVMRemoveEnumAttributeAtIndex,
    LLVMReplaceAllUsesWith, LLVMSetDLLStorageClass, LLVMSetInstructionCallConv, LLVMSetLinkage,
    LLVMSetOperand, LLVMSetTailCall, LLVMSetVisibility, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::{LLVMBasicBlockRef, LLVMContextRef, LLVMValueRef};
use llvm_pass::llvm_sys::{
    LLVMAttributeFunctionIndex, LLVMAttributeIndex, LLVMDLLStorageClass, LLVMLinkage, LLVMOpcode,
    LLVMTypeKind, LLVMVisibility,
};
use llvm_pass::{ModulePass, ModuleRef, PreservedAnalyses};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::utils::conf::CONFIG;
use crate::utils::conf::resolve_declare::ResolveDeclareConfig;
use crate::utils::conf::target_func::{
    DeclKind, FuncSymbol, ImportForm, ImportSymbol, SymbolTarget, TargetDecision,
};
use crate::utils::ir_rewrite::{
    FuncletCache, build_funclet_call, for_each_user, get_phi_incoming_terminator,
    is_non_insertable_eh_opcode, peel_constant_expr_users, replace_instruction_operand,
};
use crate::utils::{ir_link, rs2ir};
use crate::*;

const PASS_NAME: &str = "resolve_declare";
const TAG: &str = PASS_NAME;

/// 可被删除的外部声明（函数或全局变量）
#[derive(Clone, Copy)]
enum DeclValue<'ctx> {
    Function(FunctionValue<'ctx>),
    Global(GlobalValue<'ctx>),
}

impl<'ctx> DeclValue<'ctx> {
    #[inline]
    fn as_value_ref(self) -> LLVMValueRef {
        match self {
            Self::Function(func) => func.as_value_ref(),
            Self::Global(global) => global.as_value_ref(),
        }
    }

    #[inline]
    fn display_name(self) -> String {
        match self {
            Self::Function(func) => func
                .get_name()
                .to_str()
                .map_or_else(|_| "<non-utf8>".to_owned(), ToOwned::to_owned),
            Self::Global(global) => global
                .get_name()
                .to_str()
                .map_or_else(|_| "<non-utf8>".to_owned(), ToOwned::to_owned),
        }
    }

    /// SAFETY: 调用方必须保证该声明已无任何 User，且自身仍是模块中的声明。
    #[inline]
    unsafe fn delete(self) {
        unsafe {
            match self {
                Self::Function(func) => func.delete(),
                Self::Global(global) => global.delete(),
            }
        }
    }
}

/// 同一动态符号名下的全部声明与解析桩元数据
struct ResolverGroup<'ctx> {
    lookup_name: String,
    candidate_names: Vec<String>,
    level: u8,
    targets: Vec<(DeclValue<'ctx>, String, ImportForm)>,
}

/// 判断链接属性是否属于“可动态解析的外部导入声明”
#[inline]
fn is_import_linkage(linkage: Linkage, dll_storage: LLVMDLLStorageClass) -> bool {
    matches!(
        linkage,
        Linkage::External | Linkage::ExternalWeak | Linkage::DLLImport
    ) || matches!(dll_storage, LLVMDLLStorageClass::LLVMDLLImportStorageClass)
}

/// LLVM 22 C API 未暴露 `GlobalValue::isDSOLocal()`，通过打印单条声明做轻量判定。
///
/// `dso_local` 表示该符号由当前链接单元负责解析，通常来自同 crate 的其他 CGU、
/// 静态库或 `-Bsymbolic` 场景，不能改写为运行期动态解析。
///
/// 必须做**整词精确匹配**：声明文本中 `dso_local` 关键字总是独立出现在
/// `declare dso_local ptr @foo` 或 `@g = external dso_local global ptr` 位置，
/// 而符号名（如 `@_ZN9dso_local3fooEv`）或带引号的名字 `@"dso_local"` 都只会
/// 作为含 `@` 前缀的完整 token 出现，不会被误判。
unsafe fn is_dso_local_decl(value_ref: LLVMValueRef) -> bool {
    unsafe {
        let msg = LLVMPrintValueToString(value_ref);
        if msg.is_null() {
            return false;
        }
        let bytes = CStr::from_ptr(msg).to_bytes();
        let is_dso_local = bytes
            .split(|&byte| byte.is_ascii_whitespace())
            .any(|token| token == b"dso_local");
        LLVMDisposeMessage(msg);
        is_dso_local
    }
}

/// 判断声明是否带 `hidden` / `protected` 可见性（通常不是动态库导出符号）
unsafe fn has_restricted_visibility(value_ref: LLVMValueRef) -> bool {
    unsafe {
        matches!(
            LLVMGetVisibility(value_ref),
            LLVMVisibility::LLVMHiddenVisibility | LLVMVisibility::LLVMProtectedVisibility
        )
    }
}

/// 插件/LLVM 内部生成符号，禁止再次被解析
#[inline]
fn is_internal_or_generated_name(name: &str) -> bool {
    name.starts_with("llvm.") || name.starts_with("_llvm_") || name.starts_with("__llvm_")
}

/// 判断指令是否为 `llvm.*` 内建函数调用（其常量操作数不能被运行期值替换）
unsafe fn is_llvm_intrinsic_call(inst: LLVMValueRef) -> bool {
    unsafe {
        let called = LLVMGetCalledValue(inst);
        if called.is_null() || LLVMIsAFunction(called).is_null() {
            return false;
        }
        let mut name_len = 0usize;
        let name_ptr = LLVMGetValueName2(called, &mut name_len);
        !name_ptr.is_null()
            && name_len >= 5
            && std::slice::from_raw_parts(name_ptr as *const u8, name_len).starts_with(b"llvm.")
    }
}

/// 判断函数是否带 `naked` 属性（naked 函数中禁止插入普通调用）
unsafe fn function_is_naked(func: LLVMValueRef) -> bool {
    unsafe {
        let kind = LLVMGetEnumAttributeKindForName(b"naked".as_ptr() as *const c_char, 5);
        if kind == 0 {
            return false;
        }
        !LLVMGetEnumAttributeAtIndex(func, LLVMAttributeFunctionIndex as LLVMAttributeIndex, kind)
            .is_null()
    }
}

/// 在每个基本块顶部（跳过 PHI、入口块 alloca 与 EH pad）选择一个既支配
/// 所有普通指令使用、又支配 PHI 前驱边的调用插入点。
unsafe fn find_block_anchor(bb: LLVMBasicBlockRef) -> Option<LLVMValueRef> {
    unsafe {
        let parent = LLVMGetBasicBlockParent(bb);
        let entry = if parent.is_null() {
            std::ptr::null_mut()
        } else {
            LLVMGetEntryBasicBlock(parent)
        };

        let mut inst = LLVMGetFirstInstruction(bb);
        while !inst.is_null() && LLVMGetInstructionOpcode(inst) == LLVMOpcode::LLVMPHI {
            inst = LLVMGetNextInstruction(inst);
        }
        if bb == entry {
            while !inst.is_null() && LLVMGetInstructionOpcode(inst) == LLVMOpcode::LLVMAlloca {
                inst = LLVMGetNextInstruction(inst);
            }
        }
        // WinEH pad 自身不可在之前插入普通调用，改为在其后选择锚点。
        while !inst.is_null()
            && matches!(
                LLVMGetInstructionOpcode(inst),
                LLVMOpcode::LLVMLandingPad | LLVMOpcode::LLVMCatchPad | LLVMOpcode::LLVMCleanupPad
            )
        {
            inst = LLVMGetNextInstruction(inst);
        }
        if inst.is_null() || LLVMGetInstructionOpcode(inst) == LLVMOpcode::LLVMCatchSwitch {
            return None;
        }
        Some(inst)
    }
}

/// 按 `(resolver, basic block)` 缓存解析桩调用，保证同块内所有使用共享一次调用，
/// 且调用位于块顶部，支配块内任意位置的 User 与前驱 PHI 边。
unsafe fn ensure_block_resolver_call(
    ctx_ref: LLVMContextRef,
    resolver_fn_ref: LLVMValueRef,
    block: LLVMBasicBlockRef,
    cache: &mut FxHashMap<(usize, usize), LLVMValueRef>,
    funclet_cache: &mut FuncletCache,
) -> Option<LLVMValueRef> {
    unsafe {
        let key = (resolver_fn_ref as usize, block as usize);
        if let Some(&call_ref) = cache.get(&key) {
            return Some(call_ref);
        }
        let parent = LLVMGetBasicBlockParent(block);
        if parent.is_null() || function_is_naked(parent) {
            return None;
        }
        let anchor = find_block_anchor(block)?;
        let call_ref = build_funclet_call(
            ctx_ref,
            resolver_fn_ref,
            anchor,
            block,
            funclet_cache,
            c"sym_ptr",
        )?;
        cache.insert(key, call_ref);
        Some(call_ref)
    }
}

// ======================= 原地跳板（Thunk）路径 =======================

/// 无法在跳板内安全转发的参数属性：
/// - `preallocated` / `inalloca` 需要调用点携带对应 operand bundle；
/// - `immarg` 要求实参为立即数常量，跳板形参无法满足。
const THUNK_UNSUPPORTED_PARAM_ATTRS: &[&str] = &["preallocated", "inalloca", "immarg"];

/// 禁止走跳板路径的函数级属性：
/// - `returns_twice`（`setjmp` / `_setjmp` / `vfork`）：跳板会建立独立栈帧，
///   `longjmp` 返回到已销毁的跳板栈帧必然栈破坏；且后端会强制禁用其尾调用优化；
/// - `naked`：naked 函数体内不允许插入普通调用。
const THUNK_UNSUPPORTED_FN_ATTRS: &[&str] = &["returns_twice", "naked"];

/// 需要复制到转发调用（Return 索引 0、参数索引 1..=N）上的 ABI / 语义属性。
const CALL_SITE_ABI_ATTRS: &[&str] = &[
    "sret",
    "byval",
    "byref",
    "inreg",
    "nest",
    "zeroext",
    "signext",
    "align",
    "noalias",
    "nocapture",
    "captures",
    "noundef",
    "nonnull",
    "dereferenceable",
    "dereferenceable_or_null",
    "dead_on_unwind",
    "writable",
    "returned",
    "swiftself",
    "swifterror",
    "swiftasync",
];

/// 声明转为定义后必须剥离的函数级属性。
///
/// 跳板内部会调用解析桩并写入 `static CACHE: AtomicPtr`，因此 `nocallback`、
/// `memory(none)` / `readnone` / `readonly` / `speculatable` / `willreturn` /
/// `nosync` / `norecurse` / `builtin` 等属性会违反别名分析与副作用契约，必须移除；
/// `nounwind`、`uwtable` 与各 ABI 参数属性保持不变。
const UNSAFE_FN_ATTRS: &[&str] = &[
    "nocallback",
    "memory",
    "readnone",
    "readonly",
    "writeonly",
    "argmemonly",
    "inaccessiblememonly",
    "inaccessiblemem_or_argmemonly",
    "speculatable",
    "willreturn",
    "nosync",
    "norecurse",
    "builtin",
];

/// 惰性缓存的属性 kind ID，避免在大模块的热循环里反复做 FFI 字符串哈希查找
static UNSUPPORTED_PARAM_KINDS: OnceLock<Vec<c_uint>> = OnceLock::new();
static UNSUPPORTED_FN_KINDS: OnceLock<Vec<c_uint>> = OnceLock::new();
static CALL_SITE_KINDS: OnceLock<Vec<c_uint>> = OnceLock::new();
static UNSAFE_FN_KINDS: OnceLock<Vec<c_uint>> = OnceLock::new();

#[inline]
unsafe fn attr_kind(name: &str) -> c_uint {
    unsafe { LLVMGetEnumAttributeKindForName(name.as_ptr() as *const c_char, name.len()) }
}

/// 惰性解析并缓存一组属性名对应的 kind ID（丢弃当前 LLVM 不识别的名字）
fn cached_kinds(cell: &'static OnceLock<Vec<c_uint>>, names: &[&str]) -> &'static [c_uint] {
    cell.get_or_init(|| {
        names
            .iter()
            .map(|name| unsafe { attr_kind(name) })
            .filter(|&kind| kind != 0)
            .collect()
    })
}

/// 判断声明是否存在跳板无法转发的参数属性
unsafe fn has_unsupported_param_attrs(fn_ref: LLVMValueRef, param_count: c_uint) -> bool {
    unsafe {
        let kinds = cached_kinds(&UNSUPPORTED_PARAM_KINDS, THUNK_UNSUPPORTED_PARAM_ATTRS);
        for idx in 1..=param_count {
            for &kind in kinds {
                if !LLVMGetEnumAttributeAtIndex(fn_ref, idx as LLVMAttributeIndex, kind).is_null() {
                    return true;
                }
            }
        }
        false
    }
}

/// 判断声明是否存在禁止走跳板路径的函数级属性
unsafe fn has_unsupported_fn_attrs(fn_ref: LLVMValueRef) -> bool {
    unsafe {
        let kinds = cached_kinds(&UNSUPPORTED_FN_KINDS, THUNK_UNSUPPORTED_FN_ATTRS);
        kinds.iter().any(|&kind| {
            !LLVMGetEnumAttributeAtIndex(
                fn_ref,
                LLVMAttributeFunctionIndex as LLVMAttributeIndex,
                kind,
            )
            .is_null()
        })
    }
}

/// 将原声明 Return / 参数上的 ABI 属性复制到跳板内的转发调用上
unsafe fn copy_call_site_attrs(fn_ref: LLVMValueRef, call_ref: LLVMValueRef, param_count: c_uint) {
    unsafe {
        let kinds = cached_kinds(&CALL_SITE_KINDS, CALL_SITE_ABI_ATTRS);
        for idx in 0..=param_count {
            for &kind in kinds {
                let attr = LLVMGetEnumAttributeAtIndex(fn_ref, idx as LLVMAttributeIndex, kind);
                if !attr.is_null() {
                    LLVMAddCallSiteAttribute(call_ref, idx as LLVMAttributeIndex, attr);
                }
            }
        }
    }
}

/// 剥离声明阶段残留的回调 / 内存效应 / 可推测 / 不可递归等失效属性
unsafe fn strip_unsafe_fn_attrs(fn_ref: LLVMValueRef) {
    unsafe {
        let kinds = cached_kinds(&UNSAFE_FN_KINDS, UNSAFE_FN_ATTRS);
        for &kind in kinds {
            LLVMRemoveEnumAttributeAtIndex(
                fn_ref,
                LLVMAttributeFunctionIndex as LLVMAttributeIndex,
                kind,
            );
        }
    }
}

/// 判断外部函数声明是否可原地转换为跳板定义。
///
/// 走跳板路径的前提：
/// - 非变参函数（IR 无法在函数体内访问可变参数）；
/// - 强符号导入（`External` / `DLLImport`）；`ExternalWeak` 需要保留 null 语义；
/// - 未绑定 Comdat、未指定自定义 `section`；
/// - 不含 `preallocated` / `inalloca` / `immarg` 等无法安全转发的参数属性；
/// - 不含 `returns_twice` / `naked` 等禁止跳板的函数级属性。
unsafe fn can_convert_to_thunk(fn_ref: LLVMValueRef) -> bool {
    unsafe {
        let fn_ty = LLVMGlobalGetValueType(fn_ref);
        if fn_ty.is_null() || LLVMIsFunctionVarArg(fn_ty) != 0 {
            return false;
        }
        if !matches!(
            LLVMGetLinkage(fn_ref),
            LLVMLinkage::LLVMExternalLinkage | LLVMLinkage::LLVMDLLImportLinkage
        ) {
            return false;
        }
        if !LLVMGetComdat(fn_ref).is_null() {
            return false;
        }
        // 自定义 section 对声明本身无意义，但原地转为定义后会把跳板代码放进该节区。
        let section = LLVMGetSection(fn_ref);
        if !section.is_null() && !CStr::from_ptr(section).to_bytes().is_empty() {
            return false;
        }
        if has_unsupported_fn_attrs(fn_ref) {
            return false;
        }
        let param_count = LLVMCountParams(fn_ref);
        !has_unsupported_param_attrs(fn_ref, param_count)
    }
}

/// 将外部函数声明原地改写为 `define internal @foo` 跳板：
///
/// ```text
/// define internal <ret> @foo(<params>) {
/// entry:
///   %sym_ptr = call ptr @_llvm_resolve_N()
///   %fwd     = tail call <ret> %sym_ptr(<params>)
///   ret <ret> %fwd
/// }
/// ```
///
/// 调用点、ConstantExpr、PHI、全局函数指针表与 WinEH funclet 均无需改动。
unsafe fn convert_decl_to_thunk(
    ctx_ref: LLVMContextRef,
    fn_ref: LLVMValueRef,
    resolver_ref: LLVMValueRef,
) -> bool {
    unsafe {
        let fn_ty = LLVMGlobalGetValueType(fn_ref);
        let resolver_ty = LLVMGlobalGetValueType(resolver_ref);
        if fn_ty.is_null() || resolver_ty.is_null() {
            return false;
        }

        let entry = LLVMAppendBasicBlockInContext(ctx_ref, fn_ref, c"entry".as_ptr());
        if entry.is_null() {
            return false;
        }

        // 从这里开始 `fn_ref` 已从 declaration 变为 definition；任何失败分支都必须
        // 删除 `entry`，把函数恢复成干净的外部声明，否则会留下无 terminator 的
        // 基本块直接触发 LLVM Verifier 崩溃。
        let builder = LLVMCreateBuilderInContext(ctx_ref);
        if builder.is_null() {
            LLVMDeleteBasicBlock(entry);
            return false;
        }
        LLVMPositionBuilderAtEnd(builder, entry);

        let resolved = LLVMBuildCall2(
            builder,
            resolver_ty,
            resolver_ref,
            std::ptr::null_mut(),
            0,
            c"sym_ptr".as_ptr(),
        );
        if resolved.is_null() {
            LLVMDisposeBuilder(builder);
            LLVMDeleteBasicBlock(entry);
            return false;
        }

        let param_count = LLVMCountParams(fn_ref);
        let mut args: Vec<LLVMValueRef> = vec![std::ptr::null_mut(); param_count as usize];
        if param_count > 0 {
            LLVMGetParams(fn_ref, args.as_mut_ptr());
        }

        // `void` 返回值的调用指令不允许命名，需使用空名字。
        let ret_ty = LLVMGetReturnType(fn_ty);
        let returns_void =
            ret_ty.is_null() || LLVMGetTypeKind(ret_ty) == LLVMTypeKind::LLVMVoidTypeKind;
        let fwd_name = if returns_void {
            c"".as_ptr()
        } else {
            c"fwd".as_ptr()
        };

        let fwd = LLVMBuildCall2(
            builder,
            fn_ty,
            resolved,
            args.as_mut_ptr(),
            param_count,
            fwd_name,
        );
        if fwd.is_null() {
            LLVMDisposeBuilder(builder);
            LLVMDeleteBasicBlock(entry);
            return false;
        }

        // 透传调用约定与 ABI 属性，并标记为 tail call，使后端在解析命中后
        // 编译为单条尾跳（无额外栈帧）。
        LLVMSetInstructionCallConv(fwd, LLVMGetFunctionCallConv(fn_ref));
        copy_call_site_attrs(fn_ref, fwd, param_count);
        LLVMSetTailCall(fwd, 1);

        let terminator = if returns_void {
            LLVMBuildRetVoid(builder)
        } else {
            LLVMBuildRet(builder, fwd)
        };
        LLVMDisposeBuilder(builder);
        if terminator.is_null() {
            LLVMDeleteBasicBlock(entry);
            return false;
        }

        // 剥离声明阶段的回调 / 内存效应 / 可推测 / 不可递归属性，避免误优化。
        strip_unsafe_fn_attrs(fn_ref);

        // 最后收敛链接属性：`setLinkage(Internal)` 会同步把可见性重置为 Default、
        // 清除 dllimport storage class，并因 local linkage 隐式置位 dso_local，
        // 从而避免重复符号冲突以及解析桩在当前镜像导出表中查找到跳板自身。
        // 必须放在函数体构建成功之后，避免中途失败留下无函数体的 internal 声明。
        LLVMSetLinkage(fn_ref, LLVMLinkage::LLVMInternalLinkage);
        LLVMSetVisibility(fn_ref, LLVMVisibility::LLVMDefaultVisibility);
        LLVMSetDLLStorageClass(fn_ref, LLVMDLLStorageClass::LLVMDefaultStorageClass);

        true
    }
}

/// 指令级替换路径的统计结果
struct FallbackOutcome {
    rewritten: usize,
    removed: bool,
}

/// 全局外部变量 / 变参函数 / 弱符号函数等无法原地转换为跳板的目标，
/// 沿用 ConstantExpr 展开 + 块顶解析调用 + 操作数替换的兜底路径。
#[allow(clippy::too_many_arguments)]
unsafe fn rewrite_decl_uses_instruction_level(
    ctx_ref: LLVMContextRef,
    decl_ref: LLVMValueRef,
    raw_name: &str,
    form: ImportForm,
    resolver_ref: LLVMValueRef,
    call_cache: &mut FxHashMap<(usize, usize), LLVMValueRef>,
    funclet_cache: &mut FuncletCache,
    tag: &str,
    module: &ModuleRef<'_>,
) -> FallbackOutcome {
    let mut rewritten = 0usize;

    unsafe {
        peel_constant_expr_users(ctx_ref, decl_ref);

        let mut user_insts = Vec::new();
        let mut seen_insts = FxHashSet::default();
        for_each_user(decl_ref, |user| {
            if !LLVMIsAInstruction(user).is_null() && seen_insts.insert(user as usize) {
                user_insts.push(user);
            }
        });

        for inst in user_insts {
            let opcode = LLVMGetInstructionOpcode(inst);

            // PHI 边：在同一前驱块顶部插入一次解析调用，并重写对应入边。
            if opcode == LLVMOpcode::LLVMPHI {
                let incoming_count = LLVMCountIncoming(inst);
                for idx in 0..incoming_count {
                    if LLVMGetIncomingValue(inst, idx) != decl_ref {
                        continue;
                    }
                    let Some((incoming_bb, _terminator)) = get_phi_incoming_terminator(inst, idx)
                    else {
                        continue;
                    };
                    let Some(call_ref) = ensure_block_resolver_call(
                        ctx_ref,
                        resolver_ref,
                        incoming_bb,
                        call_cache,
                        funclet_cache,
                    ) else {
                        continue;
                    };
                    LLVMSetOperand(inst, idx, call_ref);
                    rewritten += 1;
                }
                continue;
            }

            if is_non_insertable_eh_opcode(opcode) {
                continue;
            }

            // LLVM 内建函数要求部分操作数为常量，不能替换成运行期指针。
            if matches!(
                opcode,
                LLVMOpcode::LLVMCall | LLVMOpcode::LLVMInvoke | LLVMOpcode::LLVMCallBr
            ) && is_llvm_intrinsic_call(inst)
            {
                pdebug!(
                    tag,
                    module,
                    "跳过引用 {} 的 LLVM 内建调用（需要常量操作数）。",
                    raw_name
                );
                continue;
            }

            let parent_bb = LLVMGetInstructionParent(inst);
            if parent_bb.is_null() {
                continue;
            }
            let Some(call_ref) = ensure_block_resolver_call(
                ctx_ref,
                resolver_ref,
                parent_bb,
                call_cache,
                funclet_cache,
            ) else {
                continue;
            };

            // `__imp_foo` 指针槽：`load ptr, ptr @__imp_foo` 的语义是
            // “读取导入地址”，应将整条 load 替换为解析桩返回值。
            if matches!(form, ImportForm::ImportPointer | ImportForm::DelayLoad) {
                if opcode == LLVMOpcode::LLVMLoad
                    && LLVMGetOperand(inst, 0) == decl_ref
                    && LLVMGetTypeKind(LLVMTypeOf(inst)) == LLVMTypeKind::LLVMPointerTypeKind
                {
                    LLVMReplaceAllUsesWith(inst, call_ref);
                    LLVMInstructionEraseFromParent(inst);
                    rewritten += 1;
                } else {
                    pdebug!(
                        tag,
                        module,
                        "导入指针槽 {} 存在非 load 使用，保留原声明。",
                        raw_name
                    );
                }
                continue;
            }

            // 直接调用 / invoke / callbr：仅替换被调操作数。
            // LLVM 22 的 CallBase 将 callee 放在参数之后（invoke/callbr
            // 之后还有 successor 操作数），因此从末尾向前查找最后一个
            // 等于 decl_ref 的操作数，避免误改同名实参。
            let is_call_base = matches!(
                opcode,
                LLVMOpcode::LLVMCall | LLVMOpcode::LLVMInvoke | LLVMOpcode::LLVMCallBr
            );
            if is_call_base && LLVMGetCalledValue(inst) == decl_ref {
                let num_ops = LLVMGetNumOperands(inst);
                for idx in (0..num_ops).rev() {
                    let idx = idx as c_uint;
                    if LLVMGetOperand(inst, idx) == decl_ref {
                        LLVMSetOperand(inst, idx, call_ref);
                        rewritten += 1;
                        break;
                    }
                }
            }

            // 其余作为函数指针参数、存储值、返回值、select/icmp 操作数等。
            rewritten += replace_instruction_operand(inst, decl_ref, call_ref);
        }

        if LLVMGetFirstUse(decl_ref).is_null() {
            FallbackOutcome {
                rewritten,
                removed: true,
            }
        } else {
            pdebug!(
                tag,
                module,
                "外部导入 {} 仍存在常量/元数据级静态引用，已保留原声明。",
                raw_name
            );
            FallbackOutcome {
                rewritten,
                removed: false,
            }
        }
    }
}

/// 解析桩 IR 文本中引用的全部外部符号名（`declare ... @name(...)`）。
///
/// 解析桩被链接进宿主模块后，其对 libc 等符号的调用会与宿主模块的同名声明合并；
/// 若这些符号同时被本 Pass 改写为跳板 / 指令级替换，解析桩就会回调自身解析桩，
/// 形成 `_llvm_resolve → lib_unknown::resolve → _llvm_resolve` 的无限递归。
/// 因此这些符号必须整体排除在本轮改写之外。
fn collect_ir_external_symbols(ir_text: &str) -> FxHashSet<String> {
    let mut out = FxHashSet::default();
    for line in ir_text.lines() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("declare") {
            continue;
        }
        let Some(at) = trimmed.find('@') else {
            continue;
        };
        let rest = &trimmed[at + 1..];
        let Some(paren) = rest.find('(') else {
            continue;
        };
        let mut name = rest[..paren].trim().to_owned();
        if name.len() >= 2 && name.starts_with('"') && name.ends_with('"') {
            name = name[1..name.len() - 1].to_owned();
        }
        if !name.is_empty() {
            out.insert(name);
        }
    }
    out
}

/// 收集声明在选择阶段所需的元数据
struct PickedDecl {
    lookup_name: String,
    candidate_names: Vec<String>,
    level: u8,
}

/// 根据 `target_func` 规则、内置保留表与本 Pass 默认策略决定是否解析该声明
fn pick_decl(
    raw_name: &str,
    decl_ref: LLVMValueRef,
    target: SymbolTarget,
    decl_kind: DeclKind,
    cfg: &ResolveDeclareConfig,
    module_name: &str,
) -> Option<PickedDecl> {
    if raw_name.is_empty() || !cfg.enabled {
        return None;
    }

    // 任何外部声明在动态解析前都需要剥离 `\x01` / `__imp_` 等前后缀
    let import = ImportSymbol::new(raw_name, target);
    let lookup = import.lookup_name();
    if lookup.is_empty() {
        return None;
    }

    if is_internal_or_generated_name(lookup) {
        return None;
    }

    if cfg.should_keep_symbol(lookup, raw_name) {
        pdebug!(
            TAG,
            "保留静态引用符号 {} (lookup={}, module={})",
            raw_name,
            lookup,
            module_name
        );
        return None;
    }

    let decl_scope = match import.form() {
        ImportForm::DelayLoad => DeclKind::DelayImport,
        ImportForm::ImportPointer => DeclKind::ImportSlot,
        ImportForm::Plain => decl_kind,
    };

    if import.is_delay_load() && !cfg.resolve_delay_load {
        pdebug!(TAG, "跳过延迟加载槽 {}（目标 DLL 可能尚未载入）", raw_name);
        return None;
    }

    let sym = FuncSymbol::new_import(raw_name, target, decl_scope);
    let decision = CONFIG.target_func.decide_symbol(&sym, PASS_NAME);
    // 只有明确列出 resolve_declare 的规则才视为用户已确认目标；空的 passes 是
    // 跨 Pass 通配规则，仍需经过 ABI / dso_local 安全过滤。
    let explicit = matches!(decision, TargetDecision::Explicit { .. })
        && CONFIG.target_func.has_dedicated_include(&sym, PASS_NAME);
    let rule_level = match decision {
        TargetDecision::Skip => {
            pdebug!(
                TAG,
                "target_func 规则排除符号 {} (lookup={}, kind={:?})",
                raw_name,
                lookup,
                decl_scope
            );
            return None;
        }
        TargetDecision::Explicit { level } => level,
        TargetDecision::Abstain => {
            if cfg.other_pct == 0 {
                return None;
            }
            if random_range(1..=100u8) > cfg.other_pct {
                return None;
            }
            pdebug!(
                TAG,
                "符号 {} 命中 resolve_declare.other_pct ({}%) 抽样，level={}",
                lookup,
                cfg.other_pct,
                cfg.level
            );
            None
        }
    };

    // 编译期每个 CGU 都会出现同一链接单元内的 Mangled 声明，不能默认当成共享库导入。
    // 显式 target_func 规则视为用户已确认目标，可绕过 ABI 默认限制。
    if !explicit {
        if import.is_mangled() {
            if !cfg.resolve_mangled_imports {
                pdebug!(
                    TAG,
                    "跳过 Mangled 外部声明 {}（默认仅解析 C ABI；可配置 resolve_mangled_imports 或显式规则）",
                    raw_name
                );
                return None;
            }
        } else if !cfg.resolve_plain_c {
            pdebug!(
                TAG,
                "跳过 C ABI 外部声明 {}（resolve_plain_c = false）",
                raw_name
            );
            return None;
        }
    }

    if !cfg.resolve_dso_local && unsafe { is_dso_local_decl(decl_ref) } {
        pdebug!(
            TAG,
            "跳过 dso_local 外部声明 {}（预期由当前链接单元静态解析）",
            raw_name
        );
        return None;
    }

    if !cfg.resolve_hidden_visibility && unsafe { has_restricted_visibility(decl_ref) } {
        pdebug!(
            TAG,
            "跳过 hidden/protected 可见性声明 {}（通常不是动态导出符号）",
            raw_name
        );
        return None;
    }

    let level = cfg.effective_level(rule_level);
    let candidate_names = if cfg.try_abi_candidates {
        import.candidates().map(ToOwned::to_owned).collect()
    } else {
        vec![lookup.to_owned()]
    };

    pdebug!(
        TAG,
        "选中外部声明 {} -> {} (kind={:?}, level={}, candidates={}, explicit={})",
        raw_name,
        lookup,
        decl_scope,
        level,
        candidate_names.len(),
        explicit
    );

    Some(PickedDecl {
        lookup_name: lookup.to_owned(),
        candidate_names,
        level,
    })
}

/// 将收集到的声明按动态符号名合并为解析桩分组
fn build_groups<'ctx>(
    picked: Vec<(DeclValue<'ctx>, String, ImportForm, PickedDecl)>,
) -> Vec<ResolverGroup<'ctx>> {
    let mut groups: Vec<ResolverGroup<'ctx>> = Vec::new();
    let mut index: FxHashMap<String, usize> = FxHashMap::default();

    for (decl, raw_name, form, info) in picked {
        if let Some(&idx) = index.get(&info.lookup_name) {
            let group = &mut groups[idx];
            group.level = group.level.max(info.level);
            for name in info.candidate_names {
                if !group.candidate_names.contains(&name) {
                    group.candidate_names.push(name);
                }
            }
            group.targets.push((decl, raw_name, form));
        } else {
            index.insert(info.lookup_name.clone(), groups.len());
            groups.push(ResolverGroup {
                lookup_name: info.lookup_name,
                candidate_names: info.candidate_names,
                level: info.level,
                targets: vec![(decl, raw_name, form)],
            });
        }
    }

    groups
}

pub struct ResolveDeclarePass;

impl ModulePass for ResolveDeclarePass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.resolve_declare;
        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        let inkwell_module = module.as_inkwell();
        let m = &*inkwell_module;
        let ctx_ref = unsafe { LLVMGetModuleContext(m.as_mut_ptr()) };

        let triple = m.get_triple();
        let target = SymbolTarget::from_triple(triple.as_str().to_str().unwrap_or(""));
        let module_name = module.name();

        // ==================== 阶段 0：收集所有可动态解析的外部声明 ====================
        let mut picked: Vec<(DeclValue<'_>, String, ImportForm, PickedDecl)> = Vec::new();

        for func in m.get_functions() {
            if func.get_first_basic_block().is_some()
                || unsafe { LLVMGetFirstUse(func.as_value_ref()) }.is_null()
            {
                continue;
            }
            if !is_import_linkage(func.get_linkage(), unsafe {
                LLVMGetDLLStorageClass(func.as_value_ref())
            }) {
                continue;
            }
            let Ok(raw_name) = func.get_name().to_str() else {
                pwarn!(tag, module, "跳过非 UTF-8 函数声明名，无法生成符号字符串。");
                continue;
            };
            if !cfg.resolve_functions {
                continue;
            }
            let import = ImportSymbol::new(raw_name, target);
            // `__imp_*` 是数据指针槽，不应作为函数名解析。
            if matches!(
                import.form(),
                ImportForm::ImportPointer | ImportForm::DelayLoad
            ) {
                pdebug!(
                    tag,
                    module,
                    "跳过函数声明 {}（其名称形式 {:?} 并非普通函数导入）",
                    raw_name,
                    import.form()
                );
                continue;
            }
            let Some(info) = pick_decl(
                raw_name,
                func.as_value_ref(),
                target,
                DeclKind::Import,
                cfg,
                module_name,
            ) else {
                continue;
            };
            picked.push((
                DeclValue::Function(func),
                raw_name.to_owned(),
                import.form(),
                info,
            ));
        }

        for global in m.get_globals() {
            if global.get_initializer().is_some()
                || unsafe { LLVMGetFirstUse(global.as_value_ref()) }.is_null()
            {
                continue;
            }
            if !is_import_linkage(global.get_linkage(), unsafe {
                LLVMGetDLLStorageClass(global.as_value_ref())
            }) {
                continue;
            }
            if global.is_thread_local() {
                pdebug!(
                    tag,
                    module,
                    "跳过线程局部外部变量 {}（TLS 访问需要模块 TLS 索引，不能直接替换为指针）",
                    global.get_name().to_str().unwrap_or("<non-utf8>")
                );
                continue;
            }
            let Ok(raw_name) = global.get_name().to_str() else {
                pwarn!(tag, module, "跳过非 UTF-8 全局声明名，无法生成符号字符串。");
                continue;
            };
            let import = ImportSymbol::new(raw_name, target);
            // Windows 下 `dllimport` 函数常以 `@__imp_Foo` 指针槽（GlobalValue）形式出现，
            // 因此按形态分别受 resolve_functions / resolve_data 门控。
            let is_import_slot = matches!(
                import.form(),
                ImportForm::ImportPointer | ImportForm::DelayLoad
            );
            let enabled = if is_import_slot {
                cfg.resolve_functions
            } else {
                cfg.resolve_data
            };
            if !enabled {
                continue;
            }
            let Some(info) = pick_decl(
                raw_name,
                global.as_value_ref(),
                target,
                DeclKind::Import,
                cfg,
                module_name,
            ) else {
                continue;
            };
            picked.push((
                DeclValue::Global(global),
                raw_name.to_owned(),
                import.form(),
                info,
            ));
        }

        if picked.is_empty() {
            pdebug!(tag, module, "当前模块没有需要动态解析的外部声明。");
            return PreservedAnalyses::All;
        }

        let groups = build_groups(picked);
        let total_decls: usize = groups.iter().map(|g| g.targets.len()).sum();
        pinfo!(
            tag,
            module,
            "发现 {} 个外部声明，合并为 {} 个动态解析桩，开始批量构建 IR...",
            total_decls,
            groups.len()
        );

        // ==================== 阶段 1：批量编译并链接解析桩 ====================
        // 解析桩源码为空白的分组必须同步从 `valid_groups` 中剔除，
        // 否则阶段 2 的 `.zip()` 会与 resolver 名发生错位（静默解析到错误符号）。
        let mut fn_codes = Vec::with_capacity(groups.len());
        let mut valid_groups: Vec<(ResolverGroup<'_>, String)> = Vec::with_capacity(groups.len());
        for group in groups {
            let (code, resolver_name) =
                rs2ir::resolve_sym_multi(&group.candidate_names, group.level);
            if code.is_empty() {
                pwarn!(
                    tag,
                    module,
                    "符号 {} 没有有效候选名，跳过。",
                    group.lookup_name
                );
                continue;
            }
            fn_codes.push(code);
            valid_groups.push((group, resolver_name));
        }

        if fn_codes.is_empty() {
            return PreservedAnalyses::All;
        }

        let ir_text = match rs2ir::to_ir(&fn_codes) {
            Ok(ir) => ir,
            Err(err) => {
                perror!(tag, module, "动态编译导入解析桩失败: {}", err);
                return PreservedAnalyses::All;
            }
        };

        // 解析桩自身的外部依赖（libc 等）不得参与本轮改写，否则会自递归。
        let stub_deps = collect_ir_external_symbols(&ir_text);

        if let Err(err) = ir_link::link_ir_to_module(m, ir_text, true) {
            perror!(tag, module, "链接导入解析桩 IR 失败: {}", err);
            return PreservedAnalyses::All;
        }
        // 链接解析桩已经修改了模块 IR，后续无论是否改写引用都不能再返回
        // `PreservedAnalyses::All`，否则会违反 NewPM 的分析失效契约。
        let module_mutated = true;

        // ==================== 阶段 2：原地跳板为主，指令级替换兜底 ====================
        let mut funclet_cache = FuncletCache::default();
        let mut call_cache: FxHashMap<(usize, usize), LLVMValueRef> = FxHashMap::default();
        let mut thunk_count = 0usize;
        let mut rewritten_uses = 0usize;
        let mut removed_decls = 0usize;
        let mut kept_decls = 0usize;

        for (group, resolver_name) in valid_groups {
            let Some(resolver_fn) = m.get_function(&resolver_name) else {
                pwarn!(tag, module, "链接后未找到解析桩函数: {}", resolver_name);
                continue;
            };
            let resolver_ref = resolver_fn.as_value_ref();

            for (decl, raw_name, form) in &group.targets {
                let decl_ref = decl.as_value_ref();

                // 解析桩自身依赖的符号必须保持原始导入语义，否则会自递归。
                if stub_deps.contains(raw_name.as_str())
                    || stub_deps.contains(group.lookup_name.as_str())
                {
                    kept_decls += 1;
                    pdebug!(
                        tag,
                        module,
                        "跳过 {}：解析桩自身依赖该符号，改写会导致自递归",
                        raw_name
                    );
                    continue;
                }

                // 非变参强符号函数：原地改写为 define internal 跳板，
                // 调用点 / ConstantExpr / PHI / 全局函数指针表 / WinEH funclet 均无需改动。
                if let DeclValue::Function(_) = *decl
                    && unsafe { can_convert_to_thunk(decl_ref) }
                {
                    if unsafe { convert_decl_to_thunk(ctx_ref, decl_ref, resolver_ref) } {
                        thunk_count += 1;
                        pdebug!(
                            tag,
                            module,
                            "已原地改写为 internal 跳板: {} (lookup={})",
                            raw_name,
                            group.lookup_name
                        );
                        continue;
                    }
                    pwarn!(tag, module, "跳板改写失败，回退到指令级替换: {}", raw_name);
                }

                // 全局数据 / 变参函数 / 弱符号函数：指令级操作数替换兜底。
                let outcome = unsafe {
                    rewrite_decl_uses_instruction_level(
                        ctx_ref,
                        decl_ref,
                        raw_name,
                        *form,
                        resolver_ref,
                        &mut call_cache,
                        &mut funclet_cache,
                        tag,
                        module,
                    )
                };
                rewritten_uses += outcome.rewritten;
                if outcome.removed {
                    unsafe { (*decl).delete() };
                    removed_decls += 1;
                    pdebug!(
                        tag,
                        module,
                        "已消除外部导入声明: {} (lookup={})",
                        raw_name,
                        group.lookup_name
                    );
                } else {
                    kept_decls += 1;
                }
            }
        }

        if !module_mutated && thunk_count == 0 && rewritten_uses == 0 && removed_decls == 0 {
            return PreservedAnalyses::All;
        }

        pinfo!(
            tag,
            module,
            "动态导入解析完成：原地跳板 {} 个，指令级重写 {} 处引用，彻底移除 {} 个外部声明，保留 {} 个常量级引用声明。",
            thunk_count,
            rewritten_uses,
            removed_decls,
            kept_decls
        );
        PreservedAnalyses::None
    }
}
