// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/resolve_declare.rs

//! 动态符号解析 Pass：基于系统库白名单与解析桩改写外部声明与调用，支持
//! delayed-load、TLS、ConstantExpr 及 mem/math 桩注入；配置见 `[resolve_declare]`
//! 与 `docs/passes/resolve_declare.md`。

use std::ffi::{CStr, c_char, c_uint};
use std::sync::LazyLock;

use lib_unknown::rand::core::random_range;
use llvm_pass::inkwell::module::Linkage;
use llvm_pass::inkwell::values::{AsValueRef, FunctionValue, GlobalValue};
use llvm_pass::llvm_sys::comdat::LLVMGetComdat;
use llvm_pass::llvm_sys::core::{
    LLVMAddCallSiteAttribute, LLVMAddFunction, LLVMAppendBasicBlockInContext, LLVMBuildCall2,
    LLVMBuildRet, LLVMBuildRetVoid, LLVMCountIncoming, LLVMCountParams, LLVMCreateBuilderInContext,
    LLVMDeleteBasicBlock, LLVMDisposeBuilder, LLVMDisposeMessage, LLVMGetAttributeCountAtIndex,
    LLVMGetAttributesAtIndex, LLVMGetBasicBlockParent, LLVMGetBasicBlockTerminator,
    LLVMGetCalledValue, LLVMGetDLLStorageClass, LLVMGetEntryBasicBlock,
    LLVMGetEnumAttributeAtIndex, LLVMGetEnumAttributeKind, LLVMGetEnumAttributeKindForName,
    LLVMGetFirstBasicBlock, LLVMGetFirstFunction, LLVMGetFirstInstruction, LLVMGetFirstUse,
    LLVMGetFunctionCallConv, LLVMGetIncomingBlock, LLVMGetIncomingValue, LLVMGetInstructionOpcode,
    LLVMGetInstructionParent, LLVMGetLinkage, LLVMGetModuleContext, LLVMGetNamedFunction,
    LLVMGetNextBasicBlock, LLVMGetNextFunction, LLVMGetNextInstruction, LLVMGetNumOperands,
    LLVMGetOperand, LLVMGetParams, LLVMGetReturnType, LLVMGetSection, LLVMGetTypeKind,
    LLVMGetValueName2, LLVMGetVisibility, LLVMGlobalGetValueType, LLVMInstructionEraseFromParent,
    LLVMIsAConstantExpr, LLVMIsAFunction, LLVMIsAInstruction, LLVMIsFunctionVarArg,
    LLVMIsStringAttribute, LLVMIsTypeAttribute, LLVMPositionBuilderAtEnd,
    LLVMPositionBuilderBefore, LLVMPrintValueToString, LLVMRemoveEnumAttributeAtIndex,
    LLVMReplaceAllUsesWith, LLVMSetDLLStorageClass, LLVMSetInstructionCallConv, LLVMSetLinkage,
    LLVMSetOperand, LLVMSetTailCall, LLVMSetVisibility, LLVMTypeOf,
};
use llvm_pass::llvm_sys::prelude::{
    LLVMAttributeRef, LLVMBasicBlockRef, LLVMBuilderRef, LLVMContextRef, LLVMModuleRef,
    LLVMValueRef,
};
use llvm_pass::llvm_sys::{
    LLVMAttributeFunctionIndex, LLVMAttributeIndex, LLVMDLLStorageClass, LLVMLinkage, LLVMOpcode,
    LLVMTypeKind, LLVMVisibility,
};
use llvm_pass::{ModulePass, ModuleRef, PreservedAnalyses};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::utils::conf::CONFIG;
use crate::utils::conf::default_rules;
use crate::utils::conf::resolve_declare::{ResolveDeclareConfig, WhitelistMode};
use crate::utils::conf::target_func::{
    DeclKind, FuncSymbol, ImportForm, ImportSymbol, PassRule, SymbolTarget, TargetDecision,
};
use crate::utils::ir_utils::{
    FuncletCache, LinkOptions, ResolveFailure, build_funclet_call, collect_const_expr_users,
    for_each_user, get_phi_incoming_terminator, is_non_insertable_eh_opcode, link_ir_to_module,
    materialize_const_expr_with_leaf, mem_builtins_ir, replace_instruction_operand,
    resolve_sym_multi, rs2ir_effective_target, to_ir,
};
use crate::*;

const PASS_NAME: &str = "ResolveDeclare";
/// `target_func` 规则键统一 snake_case；与日志展示用 [`PASS_NAME`] 解耦。
const RULE_NAME: &str = "resolve_declare";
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

    /// 删除当前模块中的该声明并从符号表移除。
    ///
    /// # Safety
    ///
    /// 调用方必须保证该声明已无任何 Use/User，且自身仍是当前存活模块中的声明；
    /// 删除后不得再访问该引用。
    #[inline]
    unsafe fn delete(self) {
        // SAFETY: 调用方已保证声明无任何 User 且属于当前存活模块；inkwell 的
        // delete 直接释放该声明并从模块符号表移除，此处不再访问旧引用。
        unsafe {
            match self {
                Self::Function(func) => func.delete(),
                Self::Global(global) => global.delete(),
            }
        }
    }
}

/// 同一动态符号名与失败策略下的全部声明与解析桩元数据
struct ResolverGroup<'ctx> {
    lookup_name: String,
    candidate_names: Vec<String>,
    level: u8,
    failure: ResolveFailure,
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

/// 按 LLVM 声明语义决定动态解析失败行为：
/// - `extern_weak` 对应弱未定义引用，失败必须返回空指针；
/// - 其余强导入（普通未定义 / `dllimport`）失败等同加载期错误，fatal。
#[inline]
fn classify_failure(
    linkage: LLVMLinkage,
    dll_storage: LLVMDLLStorageClass,
) -> Option<ResolveFailure> {
    match linkage {
        LLVMLinkage::LLVMExternalWeakLinkage => Some(ResolveFailure::ReturnNull),
        LLVMLinkage::LLVMExternalLinkage | LLVMLinkage::LLVMDLLImportLinkage => {
            Some(ResolveFailure::PrintAndTrap)
        }
        _ if matches!(dll_storage, LLVMDLLStorageClass::LLVMDLLImportStorageClass) => {
            Some(ResolveFailure::PrintAndTrap)
        }
        _ => None,
    }
}

/// LLVM 21–23 C API 未暴露 `isDSOLocal()`，通过声明文本整词匹配 `dso_local` 判定。
///
/// # Safety
///
/// `value_ref` 必须是当前存活 `LLVMContext` 中的有效 LLVM 值引用（通常为声明），
/// 且其所属模块在调用期间存活；函数只读打印文本，不修改 IR 或常量池。
unsafe fn is_dso_local_decl(value_ref: LLVMValueRef) -> bool {
    // SAFETY: value_ref 是调用方保证存活的 LLVM 值；LLVMPrintValueToString
    // 返回新分配字符串，仅只读读取文本后在返回前释放，不修改 IR/常量池。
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

/// 判断指令是否为 `llvm.*` 内建函数调用（其常量操作数不能被运行期值替换）
///
/// # Safety
///
/// `inst` 必须是当前存活模块中的有效指令引用，其被调操作数（若有）属于同一
/// 存活 `LLVMContext`；名称字节仅在调用期间借用，不修改 IR。
unsafe fn is_llvm_intrinsic_call(inst: LLVMValueRef) -> bool {
    // SAFETY: inst 为存活指令；LLVMGetCalledValue 只读读取操作数，
    // LLVMGetValueName2 返回的名称字节在读取期间有效且不保留指针。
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

/// 在块顶部（跳过 PHI、入口 alloca 与 EH pad）选择支配所有使用与 PHI 前驱边的插入点。
///
/// # Safety
///
/// `bb` 必须是当前存活模块中的有效基本块引用且其父函数存活；函数只读遍历
/// 入口块、指令链表与操作码，不修改 CFG 或 IR。
unsafe fn find_block_anchor(bb: LLVMBasicBlockRef) -> Option<LLVMValueRef> {
    // SAFETY: bb 为调用方保证存活的基本块，父函数/入口块及指令链表均属当前
    // 存活模块；以下遍历均为只读查询。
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

/// 按 `(resolver, basic block)` 缓存块顶解析调用，同块内共享一次。
///
/// # Safety
///
/// `ctx_ref`、`resolver_fn_ref` 与 `block` 必须属于同一存活 `LLVMContext`/模块，
/// 且 `resolver_fn_ref` 为存活函数、`block` 为存活基本块；`cache` 与
/// `funclet_cache` 不得持有悬空引用。函数会在选定锚点前插入调用并写入缓存。
unsafe fn ensure_block_resolver_call(
    ctx_ref: LLVMContextRef,
    resolver_fn_ref: LLVMValueRef,
    block: LLVMBasicBlockRef,
    cache: &mut FxHashMap<(usize, usize), LLVMValueRef>,
    funclet_cache: &mut FuncletCache,
) -> Option<LLVMValueRef> {
    // SAFETY: ctx_ref/resolver_fn_ref/block 同属当前存活模块与 Context；缓存命中
    // 返回的 call_ref 保持存活，未命中时 find_block_anchor 返回 block 内存活指令，
    // 由 build_funclet_call 在其前插入调用。
    unsafe {
        let key = (resolver_fn_ref as usize, block as usize);
        if let Some(&call_ref) = cache.get(&key) {
            return Some(call_ref);
        }
        let parent = LLVMGetBasicBlockParent(block);
        if parent.is_null() {
            return None;
        }
        // naked 函数内禁止插入普通调用。
        let naked_kind = LLVMGetEnumAttributeKindForName(c"naked".as_ptr(), 5);
        if naked_kind != 0
            && !LLVMGetEnumAttributeAtIndex(
                parent,
                LLVMAttributeFunctionIndex as LLVMAttributeIndex,
                naked_kind,
            )
            .is_null()
        {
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

/// 跳板无法安全转发的参数属性。
///
/// 其中 `preallocated` / `inalloca` 是类型属性（携带类型而非整数值），必须通过
/// [`LLVMGetAttributesAtIndex`] 枚举后由 [`LLVMIsTypeAttribute`] 区分，不能再按
/// 枚举属性 kind 查询（那样永远查不到）。`immarg` 是普通枚举属性。
const THUNK_UNSUPPORTED_PARAM_ATTRS: &[&str] = &["preallocated", "inalloca", "immarg"];

/// 可逐属性转发到调用点的类型属性：ABI 依赖它们原样出现在调用点上。
const FORWARDABLE_TYPE_ATTRS: &[&str] = &["sret", "byval", "byref"];

/// 禁止跳板路径的函数级属性：
/// `returns_twice` 会因 longjmp 返回已销毁的跳板栈帧而破坏栈；`naked` 禁止普通调用。
const THUNK_UNSUPPORTED_FN_ATTRS: &[&str] = &["returns_twice", "naked"];

/// 需复制到转发调用的 ABI / 语义属性（类型属性见 [`FORWARDABLE_TYPE_ATTRS`]）。
const CALL_SITE_ABI_ATTRS: &[&str] = &[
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

/// 声明转为定义后必须剥离的函数级属性，否则会违反别名分析与副作用契约。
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

/// 解析属性名对应的 kind ID，丢弃当前 LLVM 不识别的名字。
fn attr_kinds(names: &[&str]) -> Vec<c_uint> {
    names
        .iter()
        .map(|name| {
            // SAFETY: name 字节切片在调用期间有效且非空，LLVMGetEnumAttributeKindForName
            // 仅按长度读取，不保留指针、不修改 LLVMContext 状态。
            unsafe { LLVMGetEnumAttributeKindForName(name.as_ptr() as *const c_char, name.len()) }
        })
        .filter(|&kind| kind != 0)
        .collect()
}

/// 惰性缓存的属性 kind ID，避免热循环中重复查找。
static UNSUPPORTED_PARAM_KINDS: LazyLock<Vec<c_uint>> =
    LazyLock::new(|| attr_kinds(THUNK_UNSUPPORTED_PARAM_ATTRS));
static FORWARDABLE_TYPE_KINDS: LazyLock<Vec<c_uint>> =
    LazyLock::new(|| attr_kinds(FORWARDABLE_TYPE_ATTRS));
static UNSUPPORTED_FN_KINDS: LazyLock<Vec<c_uint>> =
    LazyLock::new(|| attr_kinds(THUNK_UNSUPPORTED_FN_ATTRS));
static CALL_SITE_KINDS: LazyLock<Vec<c_uint>> = LazyLock::new(|| attr_kinds(CALL_SITE_ABI_ATTRS));
static UNSAFE_FN_KINDS: LazyLock<Vec<c_uint>> = LazyLock::new(|| attr_kinds(UNSAFE_FN_ATTRS));

/// 枚举某个属性索引上的全部属性引用（枚举 / 整数 / 类型 / 字符串）。
///
/// # Safety
///
/// `fn_ref` 必须是当前存活模块/Context 中的有效函数或调用相关值，`idx` 为合法
/// 属性索引（函数索引或参数索引）；函数只读枚举属性并复制句柄，不修改 IR。
unsafe fn attrs_at(fn_ref: LLVMValueRef, idx: LLVMAttributeIndex) -> Vec<LLVMAttributeRef> {
    // SAFETY: fn_ref 为存活 LLVM 值且 idx 合法；按 LLVMGetAttributeCountAtIndex
    // 查询的数量分配缓冲区并由 LLVMGetAttributesAtIndex 填充，均为只读查询。
    unsafe {
        let count = LLVMGetAttributeCountAtIndex(fn_ref, idx);
        if count == 0 {
            return Vec::new();
        }
        let mut attrs: Vec<LLVMAttributeRef> = vec![std::ptr::null_mut(); count as usize];
        LLVMGetAttributesAtIndex(fn_ref, idx, attrs.as_mut_ptr());
        attrs.retain(|attr| !attr.is_null());
        attrs
    }
}

/// 属性 kind；字符串属性没有枚举 kind，返回 `None`。
///
/// # Safety
///
/// `attr` 必须是当前存活 `LLVMContext` 返回的有效非空属性引用；函数只读判断
/// 属性形态并查询枚举 kind，不修改属性表或常量池。
unsafe fn attr_kind(attr: LLVMAttributeRef) -> Option<c_uint> {
    // SAFETY: attr 由调用方保证非空且来自存活 Context；
    // LLVMIsStringAttribute/LLVMGetEnumAttributeKind 仅只读分派。
    unsafe {
        if LLVMIsStringAttribute(attr) != 0 {
            None
        } else {
            Some(LLVMGetEnumAttributeKind(attr))
        }
    }
}

/// 判断声明是否存在跳板无法转发的参数属性。
///
/// 类型属性（`sret` / `byval` / `byref` / `preallocated` / `inalloca` 等）不带 kind
/// 查询入口，必须整体枚举后分类：仅 [`FORWARDABLE_TYPE_ATTRS`] 可转发，其余类型属性
/// （尤其 `preallocated` / `inalloca`）一律拒绝跳板，回退到保留调用点原属性的指令级路径。
///
/// # Safety
///
/// `fn_ref` 必须是当前存活模块/Context 中的有效函数引用，`param_count` 与
/// `LLVMCountParams(fn_ref)` 一致以使 1..=param_count 索引合法；函数只读枚举
/// 参数与返回值属性，不修改函数声明。
unsafe fn has_unsupported_param_attrs(fn_ref: LLVMValueRef, param_count: c_uint) -> bool {
    // SAFETY: fn_ref 为存活函数引用，idx 遍历于合法参数属性索引范围；
    // attrs_at/attr_kind 及 LLVMIsTypeAttribute 均只读查询属性表。
    unsafe {
        for idx in 1..=param_count {
            for attr in attrs_at(fn_ref, idx as LLVMAttributeIndex) {
                let Some(kind) = attr_kind(attr) else {
                    continue;
                };
                let unsupported = if LLVMIsTypeAttribute(attr) != 0 {
                    !FORWARDABLE_TYPE_KINDS.contains(&kind)
                } else {
                    UNSUPPORTED_PARAM_KINDS.contains(&kind)
                };
                if unsupported {
                    return true;
                }
            }
        }
        false
    }
}

/// 判断声明是否存在禁止走跳板路径的函数级属性
///
/// # Safety
///
/// `fn_ref` 必须是当前存活模块/Context 中的有效函数引用；函数仅以合法函数属性
/// 索引读取枚举属性，不修改声明或常量池。
unsafe fn has_unsupported_fn_attrs(fn_ref: LLVMValueRef) -> bool {
    // SAFETY: fn_ref 为存活函数引用；LLVMAttributeFunctionIndex 是合法函数
    // 属性索引，LLVMGetEnumAttributeAtIndex 仅只读查询。
    unsafe {
        UNSUPPORTED_FN_KINDS.iter().any(|&kind| {
            !LLVMGetEnumAttributeAtIndex(
                fn_ref,
                LLVMAttributeFunctionIndex as LLVMAttributeIndex,
                kind,
            )
            .is_null()
        })
    }
}

/// 将原声明的 ABI 属性复制到跳板内的转发调用上。
///
/// 类型属性（`sret` / `byval` / `byref`）按原索引逐属性复制；调用点索引与函数属性
/// 索引一致（0 为返回值，1 起为参数）。
///
/// # Safety
///
/// `fn_ref` 与 `call_ref` 必须属于同一存活 `LLVMContext`/模块，前者是存活函数
/// 声明，后者是本次新建且尚未共享的存活调用指令；`param_count` 与函数参数数量
/// 一致。函数会向 `call_ref` 追加调用点属性，不修改常量池。
unsafe fn copy_call_site_attrs(fn_ref: LLVMValueRef, call_ref: LLVMValueRef, param_count: c_uint) {
    // SAFETY: fn_ref/call_ref 同属当前存活模块与 Context；idx 在合法属性索引内，
    // 来源属性只读枚举，目标 call_ref 为新建调用指令；LLVMAddCallSiteAttribute
    // 仅追加属性，不破坏常量池或已有 Use 链。
    unsafe {
        for idx in 0..=param_count {
            for attr in attrs_at(fn_ref, idx as LLVMAttributeIndex) {
                let Some(kind) = attr_kind(attr) else {
                    continue;
                };
                let forward = if LLVMIsTypeAttribute(attr) != 0 {
                    idx > 0 && FORWARDABLE_TYPE_KINDS.contains(&kind)
                } else {
                    CALL_SITE_KINDS.contains(&kind)
                };
                if forward {
                    LLVMAddCallSiteAttribute(call_ref, idx as LLVMAttributeIndex, attr);
                }
            }
        }
    }
}

/// 剥离声明阶段残留的回调 / 内存效应 / 可推测 / 不可递归等失效属性
///
/// # Safety
///
/// `fn_ref` 必须是当前存活模块/Context 中的有效函数引用；函数会移除函数级枚举
/// 属性，调用方须确保其已是待剥离失效属性的跳板声明，移除后不破坏 IR 语义。
unsafe fn strip_unsafe_fn_attrs(fn_ref: LLVMValueRef) {
    // SAFETY: fn_ref 为当前存活函数引用；仅按缓存的枚举 kind 移除函数级属性，
    // 不触及常量池或操作数 Use 链。
    unsafe {
        for &kind in UNSAFE_FN_KINDS.iter() {
            LLVMRemoveEnumAttributeAtIndex(
                fn_ref,
                LLVMAttributeFunctionIndex as LLVMAttributeIndex,
                kind,
            );
        }
    }
}

/// 是否可原地转为跳板：非变参强符号导入、无 Comdat/section，且无受限属性。
///
/// # Safety
///
/// `fn_ref` 必须是当前存活模块/Context 中的有效函数声明引用；函数只读查询类型、
/// 链接属性、Comdat、section 与属性，section 返回的字符串仅在调用期间借用。
unsafe fn can_convert_to_thunk(fn_ref: LLVMValueRef) -> bool {
    // SAFETY: fn_ref 为存活函数声明引用；所有查询均为只读，LLVMGetSection 返回
    // 的字符串在本次调用期间有效，不保留指针、不修改 IR。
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

/// 回滚跳板构建：释放 builder 并删除新建基本块。
///
/// # Safety
///
/// `builder` 非空时必须是本次失败构建创建且尚未释放的 builder；`blocks` 中每个
/// 非空基本块必须是本次构建新建、仍挂在该存活函数上的基本块且未被其它使用者
/// 引用。释放 builder 与删除基本块后不得再使用这些句柄。
unsafe fn abort_thunk_build(builder: LLVMBuilderRef, blocks: &[LLVMBasicBlockRef]) {
    // SAFETY: builder 与 blocks 均由本次跳板构建在返回失败前创建，尚未释放且
    // 不再被引用；LLVMDisposeBuilder 释放 builder，LLVMDeleteBasicBlock 清理
    // 新建块，之后不再访问这些句柄。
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

/// 将强符号外部函数声明原地改写为 `define internal` 跳板：
/// 解析桩按 `PrintAndTrap` 策略保证失败时不会返回空指针，跳板直接 tail call 转发。
///
/// # Safety
///
/// `ctx_ref`、`fn_ref`、`resolver_ref` 须同属当前存活模块/上下文；`fn_ref` 须是
/// 已通过 [`can_convert_to_thunk`] 检查且尚无函数体的外部函数声明，`resolver_ref`
/// 须是可无参调用并返回指针的存活解析函数。函数会把 `fn_ref` 原地改写为
/// internal 定义，原有句柄仍有效但此后不再是可扩展声明。
unsafe fn convert_decl_to_thunk(
    ctx_ref: LLVMContextRef,
    fn_ref: LLVMValueRef,
    resolver_ref: LLVMValueRef,
) -> bool {
    // SAFETY: ctx_ref 与 fn_ref/resolver_ref 同属当前存活模块且其他引用未释放；
    // fn_ref 为待转跳板的函数声明。新建入口块/调用/返回仅经 LLVM builder 操作
    // 该函数并使用合法操作数；失败时回滚新建块，最后设置 linkage/可见性字段。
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
        let blocks = [entry];

        // fn_ref 已变为 definition；构建失败必须删除新建基本块，避免残留无终结符块。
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

        // 透传调用约定与 ABI 属性；tail call 使后端可生成单条尾跳。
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

        strip_unsafe_fn_attrs(fn_ref);

        // 最后收敛为 internal，避免重复符号冲突及解析桩查到跳板自身。
        // 必须放在函数体构建成功后，避免失败时留下无函数体的 internal 声明。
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

/// 用块顶解析调用作为叶子，重建经 ConstantExpr 间接引用目标的指令操作数。
///
/// # Safety
///
/// `ctx_ref`、`decl_ref`、`resolver_ref` 必须属于同一存活模块/上下文，
/// `decl_ref` 是仍有合法引用的存活声明值，`resolver_ref` 为存活函数；缓存中
/// 句柄保持存活。函数通过新建指令与 `LLVMSetOperand` 改写已有指令，不修改
/// `ConstantExpr` 唯一化常量或其它 Use 链。
unsafe fn rewrite_const_expr_uses_with_resolver(
    ctx_ref: LLVMContextRef,
    decl_ref: LLVMValueRef,
    resolver_ref: LLVMValueRef,
    call_cache: &mut FxHashMap<(usize, usize), LLVMValueRef>,
    funclet_cache: &mut FuncletCache,
) -> usize {
    // SAFETY: ctx_ref/decl_ref/resolver_ref 同属当前存活模块与 Context，缓存
    // 句柄保持存活；只读遍历 ConstantExpr/指令 Use 链，在合法基本块/前驱边前
    // 新建指令并改写指令操作数，不触碰常量池唯一化节点。
    unsafe {
        let const_exprs = collect_const_expr_users(decl_ref);
        if const_exprs.is_empty() {
            return 0;
        }
        let seen_exprs: FxHashSet<usize> = const_exprs.iter().map(|&expr| expr as usize).collect();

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

/// 无法原地转跳板的目标（全局变量、变参/弱符号等）走指令级替换兜底路径。
///
/// # Safety
///
/// `ctx_ref`、`decl_ref`、`resolver_ref` 与 `module` 必须同属当前存活模块/上下文，
/// `decl_ref` 为仍在模块中的存活声明且在本轮改写期间不被并发修改，`resolver_ref`
/// 为存活函数，缓存句柄保持有效。函数会插入调用、改写指令操作数并删除指针槽
/// `load` 指令，但不修改 `ConstantExpr` 常量池节点。
// 参数较多用于直接传递解析上下文，避免为单一调用点引入额外结构体。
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

    // SAFETY: ctx_ref/decl_ref/resolver_ref/module 同属当前存活模块与 Context，
    // decl_ref 为待处理声明且遍历到的 User 均存活；改写只经 LLVMSetOperand、
    // replace_instruction_operand 与删除指针槽 load 完成，保留 ConstantExpr 引用。
    unsafe {
        // 先处理 ConstantExpr 间接引用，再遍历直接 Use；指针槽跳过该路径，
        // 避免把 `__imp_foo` 槽地址经 ConstantExpr 重写。
        if !matches!(form, ImportForm::ImportPointer | ImportForm::DelayLoad) {
            rewritten += rewrite_const_expr_uses_with_resolver(
                ctx_ref,
                decl_ref,
                resolver_ref,
                call_cache,
                funclet_cache,
            );
        }

        let mut user_insts = Vec::new();
        let mut seen_insts = FxHashSet::default();
        for_each_user(decl_ref, |user| {
            if !LLVMIsAInstruction(user).is_null() && seen_insts.insert(user as usize) {
                user_insts.push(user);
            }
        });

        for inst in user_insts {
            let opcode = LLVMGetInstructionOpcode(inst);

            // `__imp_foo` 指针槽仅 `load ptr` 可整体替换为解析桩返回值；
            // 先校验操作数形态，非 load 使用（含 PHI / ConstantExpr / 其他指令）
            // 不创建或复用块顶解析调用，避免留下死解析调用并保留原声明。
            if matches!(form, ImportForm::ImportPointer | ImportForm::DelayLoad) {
                let is_ptr_load = opcode == LLVMOpcode::LLVMLoad
                    && LLVMGetOperand(inst, 0) == decl_ref
                    && LLVMGetTypeKind(LLVMTypeOf(inst)) == LLVMTypeKind::LLVMPointerTypeKind;
                if !is_ptr_load {
                    pdebug!(
                        tag,
                        module,
                        "导入指针槽 {} 存在非 load 使用，保留原声明。",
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
                LLVMReplaceAllUsesWith(inst, call_ref);
                LLVMInstructionEraseFromParent(inst);
                rewritten += 1;
                continue;
            }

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

            // CallBase 的 callee 位于实参之后（invoke/callbr 之后还有 successor），
            // 从末尾向前找最后一个匹配操作数，避免误改同名实参。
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

            rewritten += replace_instruction_operand(inst, decl_ref, call_ref);
        }

        // 不可对 GlobalValue 使用 LLVMReplaceAllUsesWith：ConstantExpr 是 uniqued 常量，
        // 改写其 Use 会破坏常量池并导致 ThinLTO 崩溃；保留残余声明的静态引用即可。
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

/// `llvm.*` 数学内建 → libm/libc 导出名（数据驱动，新增映射只需改表）。
const MATH_INTRINSIC_LIBCALLS: &[(&str, &str)] = &[
    ("llvm.pow.f32", "powf"),
    ("llvm.pow.f64", "pow"),
    ("llvm.exp.f32", "expf"),
    ("llvm.exp.f64", "exp"),
    ("llvm.log.f32", "logf"),
    ("llvm.log.f64", "log"),
    ("llvm.sin.f32", "sinf"),
    ("llvm.sin.f64", "sin"),
    ("llvm.cos.f32", "cosf"),
    ("llvm.cos.f64", "cos"),
    ("llvm.tan.f32", "tanf"),
    ("llvm.tan.f64", "tan"),
];

fn math_intrinsic_libcall(name: &str) -> Option<&'static str> {
    MATH_INTRINSIC_LIBCALLS
        .iter()
        .find_map(|&(intrinsic, libcall)| (intrinsic == name).then_some(libcall))
}

/// 将数学内建调用提升为普通 libm 外部声明，纳入动态解析流程。
///
/// 只有对应 libm 导出名位于目标平台白名单中时才提升，避免把无法解析的符号
/// 引入零导入构建。返回 `(替换的调用点数, 是否修改了模块)`。
///
/// # Safety
///
/// `module_ref` 必须是当前存活模块（其所属 `LLVMContext` 存活）；函数会遍历模块
/// 函数/基本块/指令并在白名单命中时新增外部 libm 声明、改写调用被调操作数，
/// 要求调用方独占模块且遍历到的句柄有效。
unsafe fn promote_math_intrinsics(
    module_ref: LLVMModuleRef,
    target: SymbolTarget,
) -> (usize, bool) {
    // SAFETY: module_ref 为当前存活模块；遍历先缓存 next 再改写，新增声明
    // 与指令操作数替换都在同一模块/Context 内进行，保持已有句柄与 Use 链有效。
    unsafe {
        let mut promoted = 0usize;
        let mut modified = false;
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
                                    if !default_rules::is_whitelisted(sym, target) {
                                        pdebug!(
                                            TAG,
                                            "数学内建 {} 的替代符号 {} 不在目标平台白名单中，保持原样。",
                                            name,
                                            sym
                                        );
                                        inst = next;
                                        continue;
                                    }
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
                                            modified = true;
                                        }
                                    }
                                    if !decl.is_null() && LLVMGlobalGetValueType(decl) == fn_ty {
                                        let num_ops = LLVMGetNumOperands(inst);
                                        for idx in (0..num_ops).rev() {
                                            let idx = idx as c_uint;
                                            if LLVMGetOperand(inst, idx) == called {
                                                LLVMSetOperand(inst, idx, decl);
                                                promoted += 1;
                                                modified = true;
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
        (promoted, modified)
    }
}

/// 去掉 LLVM IR 符号名两侧的引号。
fn unquote_symbol(name: &str) -> String {
    let name = name.trim();
    if name.len() >= 2 && name.starts_with('"') && name.ends_with('"') {
        name[1..name.len() - 1].to_owned()
    } else {
        name.to_owned()
    }
}

/// 解析桩 IR 文本中引用的全部外部符号名：
/// 函数声明（`declare ... @name(...)`）与全局声明（`@name = external ...`）。
///
/// 解析桩自身依赖的全局变量（如 TLS / errno 槽）同样不得被本轮改写，否则会自递归。
fn collect_ir_external_symbols(ir_text: &str) -> FxHashSet<String> {
    let mut out = FxHashSet::default();
    for line in ir_text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("declare") {
            let Some(at) = trimmed.find('@') else {
                continue;
            };
            let rest = &trimmed[at + 1..];
            let Some(paren) = rest.find('(') else {
                continue;
            };
            let name = unquote_symbol(&rest[..paren]);
            if !name.is_empty() {
                out.insert(name);
            }
        } else if trimmed.starts_with('@') {
            // `@name = external global ...` / `@name = external thread_local ...`
            let Some(eq) = trimmed.find('=') else {
                continue;
            };
            let tail = trimmed[eq + 1..].trim_start();
            if !tail.starts_with("external") {
                continue;
            }
            let name = unquote_symbol(&trimmed[1..eq]);
            if !name.is_empty() {
                out.insert(name);
            }
        }
    }
    out
}

/// 收集声明在选择阶段所需的元数据
struct PickedDecl {
    lookup_name: String,
    candidate_names: Vec<String>,
    level: u8,
    failure: ResolveFailure,
}

/// 精确名或前缀命中永久拒绝名单。检查声明名、动态查询名与 ABI 回退名，
/// 避免 CoffX86 剥掉前导 `_` 后漏掉 `_start`。
fn import_permanently_denied(import: ImportSymbol<'_>) -> bool {
    if default_rules::is_denied(import.raw_name()) || default_rules::is_denied(import.lookup_name())
    {
        return true;
    }
    import.alt_name().is_some_and(default_rules::is_denied)
        || import.candidates().any(default_rules::is_denied)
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

    if lookup.starts_with("llvm.") || lookup.starts_with("_llvm_") || lookup.starts_with("__llvm_")
    {
        return None;
    }

    if import.is_delay_load() && !cfg.resolve_delay_load {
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

    // 永久拒绝名单优先于白名单命中、off 与 extra 显式规则：这些符号无法 dlsym。
    if import_permanently_denied(import) {
        *blocked += 1;
        pdebug!(TAG, "符号 {} 命中永久拒绝名单，跳过动态解析。", lookup);
        return None;
    }

    // 系统 C ABI 白名单闸门位于文本解析之前：避免对大量非白名单 mangled
    // 声明逐个调用 LLVMPrintValueToString（会反复构建全模块 SlotTracker）。
    // `extra` 模式需要先查询规则才知道是否放行，`off` 模式直接关闭闸门。
    // 拒绝名单已在上方返回，不因白名单命中或 off/extra 放行。
    let whitelisted = default_rules::is_whitelisted(lookup, import.target())
        || (import.target() == SymbolTarget::CoffX86
            && import
                .alt_name()
                .is_some_and(|alt| default_rules::is_whitelisted(alt, import.target())));
    let mut early_decision = None;
    let gate_allowed = if whitelisted {
        true
    } else {
        match cfg.whitelist {
            WhitelistMode::Strict => false,
            WhitelistMode::Extra => {
                // 只有显式列出 resolve_declare 的启用规则才能绕过白名单；
                // 通配规则（`passes` 为空）不构成显式放行。
                let decision = CONFIG.target_func.decide_symbol(&sym, RULE_NAME);
                let allowed = matches!(decision, TargetDecision::Explicit { config: Some(rule) }
                    if rule.as_resolve_declare().is_some());
                early_decision = Some(decision);
                allowed
            }
            WhitelistMode::Off => true,
        }
    };
    if !gate_allowed {
        *blocked += 1;
        pdebug!(
            TAG,
            "符号 {} 未列入系统 C ABI 白名单，跳过动态解析。",
            lookup
        );
        return None;
    }

    // 白名单关闭时仍需拦截 Mangled / 非 C ABI 声明：动态解析只针对 C 导出名。
    if import.is_mangled() {
        *blocked += 1;
        pdebug!(TAG, "跳过 Mangled 声明 {}（非 C ABI 符号）。", raw_name);
        return None;
    }

    let decision =
        early_decision.unwrap_or_else(|| CONFIG.target_func.decide_symbol(&sym, RULE_NAME));
    let (rule_level, explicit) = match decision {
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
        TargetDecision::Explicit { config } => {
            let rule_level = config
                .and_then(PassRule::as_resolve_declare)
                .and_then(|rule| rule.level);
            (rule_level, config.is_some())
        }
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
                cfg.other_level
            );
            (None, false)
        }
    };

    // Mangled / 非 C ABI 符号已在进入目标函数规则决策前拦截；此处继续做
    // dso_local / 可见性等形态过滤。
    // SAFETY: decl_ref 是调用方传入的当前模块存活声明引用；is_dso_local_decl
    // 只打印并读取文本，不修改 IR 或常量池。
    if !cfg.resolve_dso_local && unsafe { is_dso_local_decl(decl_ref) } {
        pdebug!(
            TAG,
            "跳过 dso_local 外部声明 {}（预期由当前链接单元静态解析）",
            raw_name
        );
        return None;
    }

    // SAFETY: decl_ref 是当前模块中存活的函数/全局声明引用；LLVMGetVisibility
    // 只读查询可见性，不修改 IR。
    if unsafe {
        matches!(
            LLVMGetVisibility(decl_ref),
            LLVMVisibility::LLVMHiddenVisibility | LLVMVisibility::LLVMProtectedVisibility
        )
    } {
        pdebug!(
            TAG,
            "跳过 hidden/protected 可见性声明 {}（通常不是动态导出符号）",
            raw_name
        );
        return None;
    }

    // SAFETY: decl_ref 是当前模块中存活的声明引用；LLVMGetLinkage 只读查询链接属性。
    // SAFETY: 同一 decl_ref 仍存活；LLVMGetDLLStorageClass 只读查询 DLL 存储类。
    let failure = classify_failure(unsafe { LLVMGetLinkage(decl_ref) }, unsafe {
        LLVMGetDLLStorageClass(decl_ref)
    })?;

    let level = cfg.effective_level(rule_level);

    let candidate_names: Vec<String> = import.candidates().map(ToOwned::to_owned).collect();

    pdebug!(
        TAG,
        "选中外部声明 {} -> {} (kind={:?}, level={}, candidates={}, explicit={}, failure={:?})",
        raw_name,
        lookup,
        decl_scope,
        level,
        candidate_names.len(),
        explicit,
        failure
    );

    Some(PickedDecl {
        lookup_name: lookup.to_owned(),
        candidate_names,
        level,
        failure,
    })
}

/// 将收集到的声明按「动态符号名 + 失败策略」合并为解析桩分组
fn build_groups<'ctx>(
    picked: Vec<(DeclValue<'ctx>, String, ImportForm, PickedDecl)>,
) -> Vec<ResolverGroup<'ctx>> {
    let mut groups: Vec<ResolverGroup<'ctx>> = Vec::new();
    let mut index: FxHashMap<(String, ResolveFailure), usize> = FxHashMap::default();

    for (decl, raw_name, form, info) in picked {
        let key = (info.lookup_name.clone(), info.failure);
        if let Some(&idx) = index.get(&key) {
            let group = &mut groups[idx];
            group.level = group.level.max(info.level);
            for name in info.candidate_names {
                if !group.candidate_names.contains(&name) {
                    group.candidate_names.push(name);
                }
            }
            group.targets.push((decl, raw_name, form));
        } else {
            index.insert(key, groups.len());
            groups.push(ResolverGroup {
                lookup_name: info.lookup_name,
                candidate_names: info.candidate_names,
                level: info.level,
                failure: info.failure,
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
        let mut module_modified = false;

        let inkwell_module = module.as_inkwell();
        let m = &*inkwell_module;
        // SAFETY: m 是本次 run 中存活的模块（inkwell_module 借用自 module），
        // 其指针非空；返回的 LLVMContextRef 在模块存活期间有效。
        let ctx_ref = unsafe { LLVMGetModuleContext(m.as_mut_ptr()) };

        let triple = m.get_triple();
        let triple_str = triple.as_str().to_str().unwrap_or("");
        let target = SymbolTarget::from_triple(triple_str);
        let module_name = module.name();

        // wasm 没有 dlsym/GetProcAddress 语义，白名单资产也不覆盖该目标。
        if target == SymbolTarget::Wasm {
            pdebug!(tag, module, "目标平台 wasm 不支持动态符号解析，跳过。");
            return PreservedAnalyses::All;
        }
        if target == SymbolTarget::Unknown {
            pdebug!(
                tag,
                module,
                "模块未声明目标三元组，按未知目标继续解析（白名单查询 ELF / Mach-O / COFF 并集）。"
            );
        }

        // 注入 compiler_builtins::mem 的 weak 定义以满足 mem/str 引用（Windows 暂不启用）。
        // 模块已定义这些符号时跳过，否则 ThinLTO 会因重复定义缺少 ValueInfo 而报错。
        let mem_already_defined = MEM_BUILTIN_SYMBOLS.iter().any(|name| {
            m.get_function(name)
                .is_some_and(|func| func.get_first_basic_block().is_some())
        });
        let mut mem_builtins_linked = false;
        if cfg.stub_mem_builtins && !triple_str.contains("windows") && !mem_already_defined {
            match mem_builtins_ir() {
                Ok(mem_ir) => match link_ir_to_module(m, mem_ir, LinkOptions::PRESERVE) {
                    Ok(_) => {
                        // 保持 weak 以便链接器合并，但设为 hidden，避免出现在
                        // 最终二进制的 .dynsym 导出表中。
                        for name in MEM_BUILTIN_SYMBOLS {
                            if let Some(func) = m.get_function(name) {
                                // SAFETY: func 取自当前存活模块 m 的函数表，属于同一 Context；
                                // 仅修改该函数可见性字段，不破坏常量池或 Use 链。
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
                        mem_builtins_linked = true;
                    }
                    Err(err) => {
                        pwarn!(tag, module, "注入 compiler_builtins::mem IR 失败: {}", err);
                        // 链接失败可能已部分改写模块，保守标记为已修改（`module_modified = true`）。
                        module_modified = true;
                    }
                },
                Err(err) => {
                    pwarn!(
                        tag,
                        module,
                        "生成 compiler_builtins::mem IR 失败，回退为普通导入: {}",
                        err
                    );
                }
            }
        } else if mem_already_defined {
            pdebug!(
                tag,
                module,
                "模块已定义 mem/str 符号，跳过 compiler_builtins::mem 注入。"
            );
        }
        module_modified |= mem_builtins_linked;

        // 先把 llvm.pow 等数学内建提升为普通声明，纳入统一解析流程。
        let (promoted_math, math_modified) = if cfg.resolve_math_intrinsics {
            // SAFETY: m 是当前存活模块；promote_math_intrinsics 只遍历并改写
            // 该模块内的声明与调用操作数。
            unsafe { promote_math_intrinsics(m.as_mut_ptr(), target) }
        } else {
            (0, false)
        };
        module_modified |= math_modified;
        if promoted_math > 0 {
            pdebug!(
                tag,
                module,
                "已把 {} 处 llvm.* 数学内建调用提升为普通 libm 声明。",
                promoted_math
            );
        }

        let mut picked: Vec<(DeclValue<'_>, String, ImportForm, PickedDecl)> = Vec::new();

        for func in m.get_functions() {
            if func.get_first_basic_block().is_some()
                // SAFETY: func 是当前 m 迭代得到的存活函数声明；LLVMGetFirstUse
                // 只读查询其 Use 链表。
                || unsafe { LLVMGetFirstUse(func.as_value_ref()) }.is_null()
            {
                continue;
            }
            // SAFETY: func 为当前模块中存活的函数声明；LLVMGetDLLStorageClass
            // 只读查询 DLL 存储类。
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
                // SAFETY: global 为当前 m 迭代得到的存活全局量；LLVMGetFirstUse
                // 只读查询其 Use 链表。
                || unsafe { LLVMGetFirstUse(global.as_value_ref()) }.is_null()
            {
                continue;
            }
            // SAFETY: global 是当前模块中存活的全局量；LLVMGetDLLStorageClass
            // 只读查询其 DLL 存储类。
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
            // Windows 的 `@__imp_Foo` 指针槽也以 GlobalValue 形式出现，一并交给 pick_decl。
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
            return if module_modified {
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

        let mut resolver_units: Vec<(ResolverGroup<'_>, String, String)> =
            Vec::with_capacity(groups.len());
        for group in groups {
            let (code, resolver_name) =
                resolve_sym_multi(&group.candidate_names, group.level, group.failure);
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
            return if module_modified {
                PreservedAnalyses::None
            } else {
                PreservedAnalyses::All
            };
        }

        if let Some(effective) = rs2ir_effective_target()
            && !triple_str.is_empty()
            && effective != triple_str
        {
            pwarn!(
                tag,
                module,
                "模块目标三元组 {} 与 rs2ir 编译目标 {} 不一致，解析桩可能与模块 ABI 不匹配。",
                triple_str,
                effective
            );
        }

        let fn_codes: Vec<&str> = resolver_units
            .iter()
            .map(|(_, code, _)| code.as_str())
            .collect();
        let ir_text = match to_ir(&fn_codes) {
            Ok(ir) => ir,
            Err(err) => {
                perror!(tag, module, "动态编译导入解析桩失败: {}", err);
                return if module_modified {
                    PreservedAnalyses::None
                } else {
                    PreservedAnalyses::All
                };
            }
        };

        // 解析桩自身的外部依赖（libc 等）不得参与本轮改写，否则会自递归。
        let stub_deps = collect_ir_external_symbols(&ir_text);

        if let Err(err) = link_ir_to_module(m, ir_text, LinkOptions::INTERNALIZE) {
            perror!(tag, module, "链接导入解析桩 IR 失败: {}", err);
            // 链接失败可能已部分改写模块，保守返回 None 避免复用过期分析。
            return PreservedAnalyses::None;
        }
        // 模块 IR 已修改，后续不可再返回 PreservedAnalyses::All。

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

                // 非变参强符号函数优先原地改写为 internal 跳板；弱符号必须走指令级
                // 替换以保留“失败得到 null”的可观测语义。
                if let DeclValue::Function(_) = *decl
                    && group.failure == ResolveFailure::PrintAndTrap
                    // SAFETY: decl_ref 是当前模块中存活的函数声明引用，与 ctx_ref /
                    // resolver_ref 同属一个 Context；can_convert_to_thunk 只读查询形态。
                    && unsafe { can_convert_to_thunk(decl_ref) }
                {
                    // SAFETY: decl_ref 满足原地转跳板前提且仍为存活声明，resolver_ref
                    // 为同模块存活的解析函数；改写只操作该函数与当前 Context。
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
                // SAFETY: ctx_ref、decl_ref、resolver_ref 与 module 同属当前存活模块；
                // decl_ref 仍存活且为待处理声明，缓存中的引用保持有效。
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
                    // SAFETY: outcome.removed 表明 decl 已无任何 Use/User 且声明仍在
                    // 当前存活模块中；删除后不再访问该引用。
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
            "动态导入解析完成：原地跳板 {} 个，指令级重写 {} 处引用，彻底移除 {} 个外部声明，保留 {} 个声明。",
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

#[cfg(test)]
mod tests {
    use super::import_permanently_denied;
    use crate::utils::conf::target_func::{ImportSymbol, SymbolTarget};

    #[test]
    fn deny_names_block_before_whitelist_mode() {
        for name in [
            "__dso_handle",
            "_start",
            "__libc_start_main",
            "__start_custom_section",
            "_ITM_registerTMCloneTable",
            "GLIBC_2.34",
        ] {
            let import = ImportSymbol::new(name, SymbolTarget::Elf);
            assert!(
                import_permanently_denied(import),
                "{name} 必须硬拒绝，不能交给 off/extra"
            );
        }
        let coff_start = ImportSymbol::new("_start", SymbolTarget::CoffX86);
        assert_eq!(coff_start.lookup_name(), "start");
        assert!(
            import_permanently_denied(coff_start),
            "CoffX86 剥掉前导下划线后仍须拒绝 _start"
        );
        assert!(!import_permanently_denied(ImportSymbol::new(
            "malloc",
            SymbolTarget::Elf
        )));
        assert!(!import_permanently_denied(ImportSymbol::new(
            "start",
            SymbolTarget::Elf
        )));
    }
}
