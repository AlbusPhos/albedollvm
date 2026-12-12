// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// src/passes/resolve_declare.rs

use std::ffi::{CStr, c_char, c_uint};
use std::sync::OnceLock;

use lib_unknown::rand::core::random_range;
use llvm_pass::inkwell::module::Linkage;
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue, GlobalValue};
use llvm_pass::llvm_sys::comdat::LLVMGetComdat;
use llvm_pass::llvm_sys::core::{
    LLVMAddCallSiteAttribute, LLVMAddFunction, LLVMAppendBasicBlockInContext, LLVMBuildCall2,
    LLVMBuildCondBr, LLVMBuildICmp, LLVMBuildRet, LLVMBuildRetVoid, LLVMBuildUnreachable,
    LLVMConstPointerNull, LLVMCountIncoming, LLVMCountParams, LLVMCreateBuilderInContext,
    LLVMDeleteBasicBlock, LLVMDisposeBuilder, LLVMDisposeMessage, LLVMFunctionType,
    LLVMGetBasicBlockParent, LLVMGetBasicBlockTerminator, LLVMGetCalledValue,
    LLVMGetDLLStorageClass, LLVMGetEntryBasicBlock, LLVMGetEnumAttributeAtIndex,
    LLVMGetEnumAttributeKindForName, LLVMGetFirstBasicBlock, LLVMGetFirstFunction,
    LLVMGetFirstInstruction, LLVMGetFirstUse, LLVMGetFunctionCallConv, LLVMGetGlobalParent,
    LLVMGetIncomingBlock, LLVMGetIncomingValue, LLVMGetInstructionOpcode, LLVMGetInstructionParent,
    LLVMGetLinkage, LLVMGetModuleContext, LLVMGetNamedFunction, LLVMGetNextBasicBlock,
    LLVMGetNextFunction, LLVMGetNextInstruction, LLVMGetNumOperands, LLVMGetOperand, LLVMGetParams,
    LLVMGetReturnType, LLVMGetSection, LLVMGetTypeKind, LLVMGetValueName2, LLVMGetVisibility,
    LLVMGlobalGetValueType, LLVMInstructionEraseFromParent, LLVMIsAConstantExpr, LLVMIsAFunction,
    LLVMIsAInstruction, LLVMIsFunctionVarArg, LLVMPositionBuilderAtEnd, LLVMPositionBuilderBefore,
    LLVMPrintValueToString, LLVMRemoveEnumAttributeAtIndex, LLVMReplaceAllUsesWith,
    LLVMSetDLLStorageClass, LLVMSetInstructionCallConv, LLVMSetLinkage, LLVMSetOperand,
    LLVMSetTailCall, LLVMSetVisibility, LLVMTypeOf, LLVMVoidTypeInContext,
};
use llvm_pass::llvm_sys::prelude::{
    LLVMBasicBlockRef, LLVMBuilderRef, LLVMContextRef, LLVMModuleRef, LLVMValueRef,
};
use llvm_pass::llvm_sys::{
    LLVMAttributeFunctionIndex, LLVMAttributeIndex, LLVMDLLStorageClass, LLVMIntPredicate,
    LLVMLinkage, LLVMOpcode, LLVMTypeKind, LLVMVisibility,
};
use llvm_pass::{ModulePass, ModuleRef, PreservedAnalyses};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::utils::conf::CONFIG;
use crate::utils::conf::default_rules;
use crate::utils::conf::resolve_declare::ResolveDeclareConfig;
use crate::utils::conf::target_func::{
    DeclKind, FuncSymbol, ImportForm, ImportSymbol, SymbolTarget, TargetDecision,
};
use crate::utils::ir_utils::{
    FuncletCache, MAX_CONST_EXPR_DEPTH, build_funclet_call, for_each_user,
    get_phi_incoming_terminator, is_non_insertable_eh_opcode, link_ir_to_module,
    materialize_const_expr_with_leaf, mem_builtins_ir, replace_instruction_operand,
    resolve_sym_multi, to_ir,
};
use crate::*;

const PASS_NAME: &str = "resolve_declare";
const TAG: &str = PASS_NAME;

/// 由 `stub_mem_builtins` 注入的 `compiler_builtins::mem` 符号。
const MEM_BUILTIN_SYMBOLS: &[&str] = &["memcpy", "memmove", "memset", "memcmp", "bcmp", "strlen"];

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

/// 获取（或声明）`llvm.trap` 内建函数，用于解析失败时的确定性 trap。
unsafe fn trap_fn_ref(ctx_ref: LLVMContextRef, module_ref: LLVMModuleRef) -> LLVMValueRef {
    unsafe {
        let existing = LLVMGetNamedFunction(module_ref, c"llvm.trap".as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let void_ty = LLVMVoidTypeInContext(ctx_ref);
        if void_ty.is_null() {
            return std::ptr::null_mut();
        }
        let fn_ty = LLVMFunctionType(void_ty, std::ptr::null_mut(), 0, 0);
        if fn_ty.is_null() {
            return std::ptr::null_mut();
        }
        LLVMAddFunction(module_ref, c"llvm.trap".as_ptr(), fn_ty)
    }
}

/// 回滚跳板构建：释放 builder 并删除本次新建的全部基本块，把函数恢复成干净的外部声明。
unsafe fn abort_thunk_build(builder: LLVMBuilderRef, blocks: &[LLVMBasicBlockRef]) {
    unsafe {
        if !builder.is_null() {
            LLVMDisposeBuilder(builder);
        }
        for &bb in blocks {
            if !bb.is_null() {
                LLVMDeleteBasicBlock(bb);
            }
        }
    }
}

/// 将外部函数声明原地改写为 `define internal @foo` 跳板：
///
/// ```text
/// define internal <ret> @foo(<params>) {
/// entry:
///   %sym_ptr    = call ptr @_llvm_resolve_N()
///   %resolved_ok = icmp ne ptr %sym_ptr, null
///   br i1 %resolved_ok, label %forward, label %resolve_fail
/// resolve_fail:
///   call void @llvm.trap()
///   unreachable
/// forward:
///   %fwd = tail call <ret> %sym_ptr(<params>)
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
        let fail_bb = LLVMAppendBasicBlockInContext(ctx_ref, fn_ref, c"resolve_fail".as_ptr());
        let fwd_bb = LLVMAppendBasicBlockInContext(ctx_ref, fn_ref, c"forward".as_ptr());
        let blocks = [entry, fail_bb, fwd_bb];
        if fail_bb.is_null() || fwd_bb.is_null() {
            abort_thunk_build(std::ptr::null_mut(), &blocks);
            return false;
        }

        // 从这里开始 `fn_ref` 已从 declaration 变为 definition；任何失败分支都必须
        // 删除全部新建基本块，把函数恢复成干净的外部声明，否则会留下无 terminator 的
        // 基本块直接触发 LLVM Verifier 崩溃。
        let builder = LLVMCreateBuilderInContext(ctx_ref);
        if builder.is_null() {
            abort_thunk_build(builder, &blocks);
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
            abort_thunk_build(builder, &blocks);
            return false;
        }

        // 解析桩失败时绝不能把 null 当函数指针转发：插入判空 + `llvm.trap`。
        let null_ptr = LLVMConstPointerNull(LLVMTypeOf(resolved));
        let is_ok = LLVMBuildICmp(
            builder,
            LLVMIntPredicate::LLVMIntNE,
            resolved,
            null_ptr,
            c"resolved_ok".as_ptr(),
        );
        if is_ok.is_null() || LLVMBuildCondBr(builder, is_ok, fwd_bb, fail_bb).is_null() {
            abort_thunk_build(builder, &blocks);
            return false;
        }

        LLVMPositionBuilderAtEnd(builder, fail_bb);
        let trap = trap_fn_ref(ctx_ref, LLVMGetGlobalParent(fn_ref));
        if trap.is_null() {
            abort_thunk_build(builder, &blocks);
            return false;
        }
        let trap_ty = LLVMGlobalGetValueType(trap);
        if trap_ty.is_null()
            || LLVMBuildCall2(
                builder,
                trap_ty,
                trap,
                std::ptr::null_mut(),
                0,
                c"".as_ptr(),
            )
            .is_null()
            || LLVMBuildUnreachable(builder).is_null()
        {
            abort_thunk_build(builder, &blocks);
            return false;
        }

        LLVMPositionBuilderAtEnd(builder, fwd_bb);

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
            abort_thunk_build(builder, &blocks);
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
            abort_thunk_build(std::ptr::null_mut(), &blocks);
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

/// 用块顶解析调用作为运行期叶子，重建所有“经 ConstantExpr 间接引用目标”的
/// 指令操作数。
#[allow(clippy::too_many_arguments)]
unsafe fn rewrite_const_expr_uses_with_resolver(
    ctx_ref: LLVMContextRef,
    decl_ref: LLVMValueRef,
    resolver_ref: LLVMValueRef,
    call_cache: &mut FxHashMap<(usize, usize), LLVMValueRef>,
    funclet_cache: &mut FuncletCache,
) -> usize {
    unsafe {
        // 收集从目标声明出发可达的全部 ConstantExpr。
        let mut const_exprs: Vec<LLVMValueRef> = Vec::new();
        let mut seen_exprs: FxHashSet<usize> = FxHashSet::default();
        let mut worklist: Vec<(LLVMValueRef, usize)> = vec![(decl_ref, 0)];
        while let Some((val, depth)) = worklist.pop() {
            if depth >= MAX_CONST_EXPR_DEPTH {
                continue;
            }
            for_each_user(val, |user| {
                if !LLVMIsAConstantExpr(user).is_null() && seen_exprs.insert(user as usize) {
                    const_exprs.push(user);
                    worklist.push((user, depth + 1));
                }
            });
        }
        if const_exprs.is_empty() {
            return 0;
        }

        // 找出“直接作为指令操作数”的 ConstantExpr（最外层），PHI 入边按索引处理。
        let mut uses: Vec<(LLVMValueRef, LLVMValueRef, c_uint)> = Vec::new();
        let mut seen_uses: FxHashSet<(usize, usize)> = FxHashSet::default();
        for &expr in &const_exprs {
            for_each_user(expr, |user| {
                if LLVMIsAInstruction(user).is_null()
                    || is_non_insertable_eh_opcode(LLVMGetInstructionOpcode(user))
                {
                    return;
                }
                let num_ops = LLVMGetNumOperands(user);
                for idx in 0..num_ops {
                    let idx = idx as c_uint;
                    let op = LLVMGetOperand(user, idx);
                    if !seen_exprs.contains(&(op as usize)) {
                        continue;
                    }
                    if seen_uses.insert((user as usize, idx as usize)) {
                        uses.push((user, op, idx));
                    }
                }
            });
        }

        let mut rewritten = 0usize;
        for (inst, expr, idx) in uses {
            let is_phi = LLVMGetInstructionOpcode(inst) == LLVMOpcode::LLVMPHI;
            let (block, insert_before) = if is_phi {
                let incoming_bb = LLVMGetIncomingBlock(inst, idx);
                let terminator = if incoming_bb.is_null() {
                    std::ptr::null_mut()
                } else {
                    LLVMGetBasicBlockTerminator(incoming_bb)
                };
                (incoming_bb, terminator)
            } else {
                (LLVMGetInstructionParent(inst), inst)
            };
            if block.is_null() || insert_before.is_null() {
                continue;
            }
            let Some(call_ref) =
                ensure_block_resolver_call(ctx_ref, resolver_ref, block, call_cache, funclet_cache)
            else {
                continue;
            };
            let builder = LLVMCreateBuilderInContext(ctx_ref);
            if builder.is_null() {
                continue;
            }
            LLVMPositionBuilderBefore(builder, insert_before);
            let rebuilt = materialize_const_expr_with_leaf(builder, expr, decl_ref, call_ref, 0);
            LLVMDisposeBuilder(builder);
            if let Some(rebuilt) = rebuilt {
                LLVMSetOperand(inst, idx, rebuilt);
                rewritten += 1;
            }
        }
        rewritten
    }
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
        // 先把所有经 ConstantExpr 间接引用目标的指令操作数替换为运行期解析结果。
        // 必须在直接 Use 遍历之前完成，否则折叠后的 ConstantExpr 会继续保留目标引用。
        rewritten += rewrite_const_expr_uses_with_resolver(
            ctx_ref,
            decl_ref,
            resolver_ref,
            call_cache,
            funclet_cache,
        );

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

        // 绝不可以用 `LLVMReplaceAllUsesWith` 修改 GlobalValue（Constant）的 Use：
        // 声明即使只剩 LLVMContext 中的「死 ConstantExpr」引用，也不能把这些 Use
        // 改到 null 常量上。ConstantExpr 是 uniqued 常量，就地改操作数会破坏常量池
        // 的唯一化表，导致后续 LLVM 阶段（典型是 ThinLTO ModuleSummaryIndex）读到
        // 损坏指针而 SIGSEGV / 报 "expected function definition ... value info"。
        // 这类声明直接保留即可：它已没有任何实际指令/全局初始化器引用。
        let removable = LLVMGetFirstUse(decl_ref).is_null();

        if removable {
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

/// `llvm.*` 数学内建调用 → libm/libc 导出名。
///
/// 这类内建在优化管线中不会被当作普通外部声明，但在后端合法化阶段会被展开为
/// 对 libm 的真实调用（例如 `llvm.pow.f64` → `pow`）。Pass 必须在后端之前把它们
/// 提升成普通的 libm 声明，才能进入统一的动态解析路径。
fn math_intrinsic_libcall(name: &str) -> Option<&'static str> {
    Some(match name {
        "llvm.pow.f32" => "powf",
        "llvm.pow.f64" => "pow",
        "llvm.exp.f32" => "expf",
        "llvm.exp.f64" => "exp",
        "llvm.log.f32" => "logf",
        "llvm.log.f64" => "log",
        "llvm.sin.f32" => "sinf",
        "llvm.sin.f64" => "sin",
        "llvm.cos.f32" => "cosf",
        "llvm.cos.f64" => "cos",
        "llvm.tan.f32" => "tanf",
        "llvm.tan.f64" => "tan",
        _ => return None,
    })
}

/// 把仍以 `llvm.*` 内建形式存在的数学调用提升为普通外部声明，使后续阶段能够
/// 像处理 `malloc` / `pow` 等 C 导入一样为其生成动态解析跳板。
unsafe fn promote_math_intrinsics(module_ref: LLVMModuleRef) -> usize {
    unsafe {
        let mut promoted = 0usize;
        let mut func = LLVMGetFirstFunction(module_ref);
        while !func.is_null() {
            let mut bb = LLVMGetFirstBasicBlock(func);
            while !bb.is_null() {
                let mut inst = LLVMGetFirstInstruction(bb);
                while !inst.is_null() {
                    let next = LLVMGetNextInstruction(inst);
                    let opcode = LLVMGetInstructionOpcode(inst);
                    if matches!(
                        opcode,
                        LLVMOpcode::LLVMCall | LLVMOpcode::LLVMInvoke | LLVMOpcode::LLVMCallBr
                    ) {
                        let called = LLVMGetCalledValue(inst);
                        if !called.is_null() && !LLVMIsAFunction(called).is_null() {
                            let mut name_len = 0usize;
                            let name_ptr = LLVMGetValueName2(called, &mut name_len);
                            if !name_ptr.is_null() {
                                let name =
                                    std::slice::from_raw_parts(name_ptr as *const u8, name_len);
                                if let Ok(name) = std::str::from_utf8(name)
                                    && let Some(sym) = math_intrinsic_libcall(name)
                                {
                                    let fn_ty = LLVMGlobalGetValueType(called);
                                    if fn_ty.is_null() {
                                        inst = next;
                                        continue;
                                    }
                                    let Ok(c_name) = std::ffi::CString::new(sym) else {
                                        inst = next;
                                        continue;
                                    };
                                    let mut decl =
                                        LLVMGetNamedFunction(module_ref, c_name.as_ptr());
                                    if decl.is_null() {
                                        decl = LLVMAddFunction(module_ref, c_name.as_ptr(), fn_ty);
                                        if !decl.is_null() {
                                            LLVMSetLinkage(decl, LLVMLinkage::LLVMExternalLinkage);
                                        }
                                    }
                                    if !decl.is_null() && LLVMGlobalGetValueType(decl) == fn_ty {
                                        let num_ops = LLVMGetNumOperands(inst);
                                        for idx in (0..num_ops).rev() {
                                            let idx = idx as c_uint;
                                            if LLVMGetOperand(inst, idx) == called {
                                                LLVMSetOperand(inst, idx, decl);
                                                promoted += 1;
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    inst = next;
                }
                bb = LLVMGetNextBasicBlock(bb);
            }
            func = LLVMGetNextFunction(func);
        }
        promoted
    }
}

/// 解析桩 IR 文本中引用的全部外部符号名（`declare ... @name(...)`）。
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
    import: ImportSymbol<'_>,
    decl_ref: LLVMValueRef,
    cfg: &ResolveDeclareConfig,
    module_name: &str,
    blocked: &mut usize,
) -> Option<PickedDecl> {
    let raw_name = import.raw_name();
    if raw_name.is_empty() || !cfg.enabled {
        return None;
    }

    let lookup = import.lookup_name();
    if lookup.is_empty() {
        return None;
    }

    if is_internal_or_generated_name(lookup) {
        return None;
    }

    if import.is_delay_load() {
        pdebug!(
            TAG,
            "跳过延迟加载槽 {}（延迟加载语义需由目标 DLL 自身维护）",
            raw_name
        );
        return None;
    }

    let decl_scope = match import.form() {
        ImportForm::ImportPointer => DeclKind::ImportSlot,
        ImportForm::Plain | ImportForm::DelayLoad => DeclKind::Import,
    };

    let sym = FuncSymbol::new_import(raw_name, import.target(), decl_scope);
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

    // Mangled / 非 C ABI 声明不再在此处单独判断：它们不可能命中「系统 C ABI 白名单」，
    // 会在函数末尾的白名单闸门被统一拦截（显式 target_func 规则同样不能绕过）。
    if unsafe { is_dso_local_decl(decl_ref) } {
        pdebug!(
            TAG,
            "跳过 dso_local 外部声明 {}（预期由当前链接单元静态解析）",
            raw_name
        );
        return None;
    }

    if unsafe { has_restricted_visibility(decl_ref) } {
        pdebug!(
            TAG,
            "跳过 hidden/protected 可见性声明 {}（通常不是动态导出符号）",
            raw_name
        );
        return None;
    }

    let level = cfg.effective_level(rule_level);

    // 系统 C ABI 白名单闸门。
    let whitelisted = default_rules::is_whitelisted(lookup, import.target())
        || (import.target() == SymbolTarget::CoffX86
            && import
                .alt_name()
                .is_some_and(|alt| default_rules::is_whitelisted(alt, import.target())));
    if !whitelisted {
        *blocked += 1;
        pdebug!(
            TAG,
            "符号 {} 未列入系统 C ABI 白名单，跳过动态解析。",
            lookup
        );
        return None;
    }

    let candidate_names: Vec<String> = import.candidates().map(ToOwned::to_owned).collect();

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

        let mut blocked = 0usize;

        let inkwell_module = module.as_inkwell();
        let m = &*inkwell_module;
        let ctx_ref = unsafe { LLVMGetModuleContext(m.as_mut_ptr()) };

        let triple = m.get_triple();
        let triple_str = triple.as_str().to_str().unwrap_or("");
        let target = SymbolTarget::from_triple(triple_str);
        let module_name = module.name();

        // 可选：把工具链原生的 compiler_builtins::mem 实现注入当前模块。
        // 这些 weak 定义会同时满足解析桩自身与后端 libcall 对 mem/str 的引用，
        // 从而避免把 bcmp/strlen/memcpy/memmove/memset 留成动态导入。
        // Windows 的 memcpy 符号规则与 weak 合并语义不同，暂不启用。
        //
        // 若当前模块本身已经定义了这些符号（例如 `compiler_builtins` 自身的 CGU），
        // 再次注入会产生同名 weak 定义：LLVM 链接器合并后，`-C linker-plugin-lto`
        // 的 ModuleSummaryIndex 会因定义缺少 ValueInfo 而报
        // `expected function definition memcpy to have an associated value info`，
        // 因此在“已定义”时直接跳过注入。
        let mem_already_defined = MEM_BUILTIN_SYMBOLS.iter().any(|name| {
            m.get_function(name)
                .is_some_and(|func| func.get_first_basic_block().is_some())
        });
        let mem_builtins_linked =
            if cfg.stub_mem_builtins && !triple_str.contains("windows") && !mem_already_defined {
                match mem_builtins_ir() {
                    Ok(mem_ir) => match link_ir_to_module(m, mem_ir, false) {
                        Ok(_) => {
                            // 保持 weak 以便链接器合并，但设为 hidden，避免出现在
                            // 最终二进制的 .dynsym 导出表中。
                            for name in MEM_BUILTIN_SYMBOLS {
                                if std::env::var_os("OLLVM_TEMP_NO_HIDDEN").is_some() {
                                    break;
                                }
                                if let Some(func) = m.get_function(name) {
                                    unsafe {
                                        LLVMSetVisibility(
                                            func.as_value_ref(),
                                            LLVMVisibility::LLVMHiddenVisibility,
                                        );
                                    }
                                }
                            }
                            pdebug!(
                                tag,
                                module,
                                "已注入 compiler_builtins::mem 本地 weak 定义。"
                            );
                            true
                        }
                        Err(err) => {
                            pwarn!(tag, module, "注入 compiler_builtins::mem IR 失败: {}", err);
                            false
                        }
                    },
                    Err(err) => {
                        pwarn!(
                            tag,
                            module,
                            "生成 compiler_builtins::mem IR 失败，回退为普通导入: {}",
                            err
                        );
                        false
                    }
                }
            } else {
                if mem_already_defined {
                    pdebug!(
                        tag,
                        module,
                        "模块已定义 mem/str 符号，跳过 compiler_builtins::mem 注入。"
                    );
                }
                false
            };

        // 后端会把 llvm.pow 等数学内建展开成 libm 调用；先提升为普通外部声明，
        // 让它们和普通 C 导入一样进入本 Pass 的解析流程。
        // 解析桩默认启用 `lib-unknown-sys` 的 `sys-auto-open`：未命中已加载模块时
        // 会在系统库目录中按需加载未载入的 libm，因此无需宿主显式保留 -lm。
        let promoted_math = if cfg.resolve_math_intrinsics {
            unsafe { promote_math_intrinsics(m.as_mut_ptr()) }
        } else {
            0
        };
        if promoted_math > 0 {
            pdebug!(
                tag,
                module,
                "已把 {} 处 llvm.* 数学内建调用提升为普通 libm 声明。",
                promoted_math
            );
        }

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
            let Some(info) = pick_decl(import, func.as_value_ref(), cfg, module_name, &mut blocked)
            else {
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
            // 与普通外部全局数据一并交给 `pick_decl` 判定（延迟加载槽在 pick_decl 内固定跳过）。
            let Some(info) = pick_decl(
                import,
                global.as_value_ref(),
                cfg,
                module_name,
                &mut blocked,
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
            if blocked > 0 {
                pdebug!(tag, module, "白名单闸门拦截 {} 个符号。", blocked);
            }
            return if mem_builtins_linked {
                PreservedAnalyses::None
            } else {
                PreservedAnalyses::All
            };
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
        let mut resolver_units: Vec<(ResolverGroup<'_>, String, String)> =
            Vec::with_capacity(groups.len());
        for group in groups {
            let (code, resolver_name) = resolve_sym_multi(&group.candidate_names, group.level);
            if code.is_empty() {
                pwarn!(
                    tag,
                    module,
                    "符号 {} 没有有效候选名，跳过。",
                    group.lookup_name
                );
                continue;
            }
            resolver_units.push((group, code, resolver_name));
        }

        if resolver_units.is_empty() {
            return if mem_builtins_linked {
                PreservedAnalyses::None
            } else {
                PreservedAnalyses::All
            };
        }

        let fn_codes: Vec<&str> = resolver_units
            .iter()
            .map(|(_, code, _)| code.as_str())
            .collect();
        let ir_text = match to_ir(&fn_codes) {
            Ok(ir) => ir,
            Err(err) => {
                perror!(tag, module, "动态编译导入解析桩失败: {}", err);
                return if mem_builtins_linked {
                    PreservedAnalyses::None
                } else {
                    PreservedAnalyses::All
                };
            }
        };

        // 解析桩自身的外部依赖（libc 等）不得参与本轮改写，否则会自递归。
        let stub_deps = collect_ir_external_symbols(&ir_text);

        if let Err(err) = link_ir_to_module(m, ir_text, true) {
            perror!(tag, module, "链接导入解析桩 IR 失败: {}", err);
            return if mem_builtins_linked {
                PreservedAnalyses::None
            } else {
                PreservedAnalyses::All
            };
        }
        // 链接解析桩已经修改了模块 IR，后续无论是否改写引用都不能再返回
        // `PreservedAnalyses::All`，否则会违反 NewPM 的分析失效契约。

        // ==================== 阶段 2：原地跳板为主，指令级替换兜底 ====================
        let mut funclet_cache = FuncletCache::default();
        let mut call_cache: FxHashMap<(usize, usize), LLVMValueRef> = FxHashMap::default();
        let mut thunk_count = 0usize;
        let mut rewritten_uses = 0usize;
        let mut removed_decls = 0usize;
        let mut kept_decls = 0usize;

        for (group, _, resolver_name) in resolver_units {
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

        pinfo!(
            tag,
            module,
            "动态导入解析完成：原地跳板 {} 个，指令级重写 {} 处引用，彻底移除 {} 个外部声明，保留 {} 个常量级引用声明。",
            thunk_count,
            rewritten_uses,
            removed_decls,
            kept_decls
        );
        if blocked > 0 {
            pdebug!(tag, module, "白名单闸门拦截 {} 个符号。", blocked);
        }
        PreservedAnalyses::None
    }
}
