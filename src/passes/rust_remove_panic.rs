// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/passes/rust_remove_panic.rs

//! Rust panic 处理：识别 panic 入口与相关声明，清空已定义函数体并改写直接调用点，
//! 可选将外部声明的间接引用重定向到内部终止桩；配置见 `[rust_remove_panic]` 与
//! `docs/passes/rust_remove_panic.md`。

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::{ptr, slice};

use llvm_pass::inkwell::attributes::{Attribute, AttributeLoc};
use llvm_pass::inkwell::builder::Builder;
use llvm_pass::inkwell::context::ContextRef;
use llvm_pass::inkwell::module::{Linkage, Module};
use llvm_pass::inkwell::types::{AsTypeRef, FunctionType};
use llvm_pass::inkwell::values::{
    AsValueRef, BasicMetadataValueEnum, BasicValue, BasicValueEnum, CallSiteValue, FunctionValue,
    InstructionOpcode, InstructionValue,
};
use llvm_pass::inkwell::{DLLStorageClass, GlobalVisibility};
use llvm_pass::llvm_sys::core::{
    LLVMBuildCallWithOperandBundles, LLVMCreateBuilderInContext, LLVMDisposeBuilder,
    LLVMDisposeOperandBundle, LLVMGetCalledValue, LLVMGetFunctionCallConv, LLVMGetGlobalParent,
    LLVMGetInitializer, LLVMGetModuleContext, LLVMGetNumOperandBundles,
    LLVMGetOperandBundleAtIndex, LLVMIsAGlobalVariable, LLVMPositionBuilderBefore,
    LLVMSetInitializer, LLVMSetInstructionCallConv,
};
use llvm_pass::llvm_sys::prelude::{LLVMContextRef, LLVMOperandBundleRef, LLVMValueRef};
use llvm_pass::{
    AnyValueExt, FunctionExt, InstructionExt, ModulePass, ModuleRef, PreservedAnalyses,
};
use rustc_demangle::try_demangle;

use crate::utils::conf::{
    CONFIG,
    rust_remove_panic::{PanicAction, PanicMode},
};
use crate::utils::ir_utils::{function_has_enum_attribute, replace_instruction_operand};
use crate::*;

const PASS_NAME: &str = "RustRemovePanic";
const TAG: &str = PASS_NAME;

/// 允许出现 panic 入口的 Rust 运行时命名空间。
///
/// 只有标准库 / panic 运行时自身的符号才可被清空或改写；用户 crate 中同名的
/// `unwrap_failed`、`panic_fmt` 等函数必须保持原样。
const PANIC_NAMESPACES: &[&str] = &[
    "core",
    "std",
    "alloc",
    "panic_abort",
    "panic_unwind",
    "__rustc",
];

/// panic 入口的末尾路径段模式。
///
/// - `panic` / `panic_*` 覆盖 `panic`、`panic_fmt`、`panic_bounds_check`、
///   `panic_const_*`、`panic_nounwind*` 等；不匹配 `panicking`
///   （如 `std::thread::panicking`）。`panic_count::increase` 以别的叶子结尾，不会命中；
/// - `slice*_fail` 覆盖 `slice_error_fail` 与 `slice_{start,end}_index_len_fail`；
/// - 其余为 unwinding、分配失败与断言失败等固定入口。
fn is_panic_leaf(leaf: &str) -> bool {
    leaf == "panic"
        || leaf.starts_with("panic_")
        || leaf.starts_with("begin_panic")
        || leaf.starts_with("rust_panic")
        || leaf == "rust_begin_unwind"
        || leaf == "__rust_start_panic"
        || leaf == "rust_oom"
        || matches!(
            leaf,
            "alloc_error_handler" | "__rust_alloc_error_handler" | "handle_alloc_error"
        )
        || (leaf.starts_with("slice") && leaf.ends_with("_fail"))
        || leaf.starts_with("unwrap_failed")
        || leaf.starts_with("expect_failed")
        || leaf.starts_with("assert_failed")
}

/// 去掉 LLVM 优化后缀（`.llvm.123`、`.cold`、`.part.0` 等）后再匹配，
/// 避免内联 / 合并产生的后缀让 panic 入口漏网。
fn strip_opt_suffix(name: &str) -> &str {
    let mut end = name.len();
    for marker in [
        ".llvm.",
        ".cold",
        ".part.",
        ".constprop.",
        ".isra.",
        ".lto_priv.",
    ] {
        if let Some(idx) = name.find(marker) {
            end = end.min(idx);
        }
    }
    &name[..end]
}

/// demangle 后的完整路径（无 hash 尾缀）是否为 panic 入口。
///
/// 按路径段匹配而非正则：有 `::` 时命名空间必须精确等于首段，入口判断只看末段，
/// 既避免 ReDoS 式回溯，也不会把 `my_crate::unwrap_failed` 误判为标准库入口。
/// 没有 `::` 的 no_mangle 符号（如 `__rust_alloc_error_handler`）若叶子表命中，
/// 直接视为入口，不能被命名空间检查丢掉。
fn is_panic_entry_name(candidate: &str) -> bool {
    let candidate = strip_opt_suffix(candidate);
    if !candidate.contains("::") {
        return is_panic_leaf(candidate);
    }
    let mut segments = candidate.split("::");
    let Some(root) = segments.next() else {
        return false;
    };
    if !PANIC_NAMESPACES.contains(&root) {
        return false;
    }
    segments.last().is_some_and(is_panic_leaf)
}

fn is_panic_related(function: FunctionValue<'_>, demangle_buf: &mut String) -> bool {
    let name = function.get_name().to_string_lossy();
    if !name.contains("panic")
        && !name.contains("unwind")
        && !name.contains("_fail")
        && !name.contains("rust_oom")
        && !name.contains("error_handler")
        && !name.contains("alloc_error")
    {
        return false;
    }
    let candidate = match try_demangle(&name) {
        Ok(demangled) => {
            demangle_buf.clear();
            let _ = write!(demangle_buf, "{demangled:#}");
            demangle_buf.as_str()
        }
        Err(_) => name.as_ref(),
    };
    is_panic_entry_name(candidate)
}

/// 终止调用的元数据：被调函数、调用使用的函数类型与实参。
#[derive(Clone, Copy)]
struct Terminator<'ctx> {
    ctx: ContextRef<'ctx>,
    raw_ctx: LLVMContextRef,
    callee_fn: FunctionValue<'ctx>,
    /// 实际调用使用的函数类型；恒等于 `callee_fn.get_type()`，保证类型一致。
    call_ty: FunctionType<'ctx>,
    /// `Exit` 模式下为 `Some(exit code)`；仅当被调签名接受该实参时传入。
    exit_arg: Option<BasicValueEnum<'ctx>>,
    noreturn_attr: Attribute,
    nounwind_attr: Attribute,
    cold_attr: Attribute,
}

/// 被调函数能否用 `exit code` 实参按自身签名调用。
///
/// 仅接受「首参为 i32 且（只有一个固定参数或为变参）」，或无固定参数但为变参的声明：
/// 这样调用点的函数类型与被调声明完全一致，不会出现错误类型的直接调用（UB）。
fn adapt_callee_signature<'ctx>(
    callee: FunctionValue<'ctx>,
    code_arg: Option<BasicValueEnum<'ctx>>,
) -> Option<(FunctionType<'ctx>, Option<BasicValueEnum<'ctx>>)> {
    if !callee.as_global_value().is_declaration() {
        return None;
    }
    let ty = callee.get_type();
    let params = ty.get_param_types();
    match (params.first(), code_arg) {
        (Some(&first), Some(arg))
            if first == arg.get_type().into() && (params.len() == 1 || ty.is_var_arg()) =>
        {
            Some((ty, Some(arg)))
        }
        (None, Some(arg)) if ty.is_var_arg() => Some((ty, Some(arg))),
        _ => None,
    }
}

/// 创建 / 复用专有终止定义（如 `@albedollvm.exit`）。
///
/// 类型不兼容时不能留下无函数体的 `declare`：专有符号必须是 `internal` 定义，
/// 函数体为 `call void @llvm.trap()` + `unreachable`。不调用不兼容的原符号，
/// 也不调用专有符号自己。已有同类型定义则复用，避免重复造体。
fn dedicated_termination_decl<'ctx>(
    module: &Module<'ctx>,
    ctx: ContextRef<'ctx>,
    base_name: &str,
    ty: FunctionType<'ctx>,
) -> FunctionValue<'ctx> {
    let mut index = 0usize;
    loop {
        let name = if index == 0 {
            format!("albedollvm.{base_name}")
        } else {
            format!("albedollvm.{base_name}.{index}")
        };
        match module.get_function(&name) {
            Some(existing)
                if existing.get_type() == ty && !existing.as_global_value().is_declaration() =>
            {
                return existing;
            }
            Some(existing) if existing.get_type() == ty => {
                define_dedicated_trap_body(module, ctx, existing);
                return existing;
            }
            Some(_) => index += 1,
            None => {
                let function = module.add_function(&name, ty, Some(Linkage::Internal));
                define_dedicated_trap_body(module, ctx, function);
                return function;
            }
        }
    }
}

/// 把专有符号收成 `internal` 定义，函数体只调用正确类型的 `@llvm.trap`。
fn define_dedicated_trap_body<'ctx>(
    module: &Module<'ctx>,
    ctx: ContextRef<'ctx>,
    function: FunctionValue<'ctx>,
) {
    let global = function.as_global_value();
    global.set_linkage(Linkage::Internal);
    global.set_visibility(GlobalVisibility::Default);
    global.set_dll_storage_class(DLLStorageClass::Default);
    function.set_dso_local(true);

    let trap = ensure_llvm_trap_decl(module, ctx, function);
    let entry = ctx.append_basic_block(function, "entry");
    let builder = ctx.create_builder();
    builder.position_at_end(entry);
    builder
        .build_direct_call(trap, &[], "")
        .expect("build llvm.trap in dedicated termination stub");
    builder
        .build_unreachable()
        .expect("build unreachable in dedicated termination stub");
}

/// 取得 `void @llvm.trap()` 声明。缺失或类型不对时新建正确声明，绝不返回专有符号。
fn ensure_llvm_trap_decl<'ctx>(
    module: &Module<'ctx>,
    ctx: ContextRef<'ctx>,
    dedicated: FunctionValue<'ctx>,
) -> FunctionValue<'ctx> {
    let trap_ty = ctx.void_type().fn_type(&[], false);
    if let Some(existing) = module.get_function("llvm.trap") {
        if existing.as_value_ref() != dedicated.as_value_ref() && existing.get_type() == trap_ty {
            return existing;
        }
        if existing.as_value_ref() != dedicated.as_value_ref() {
            // 错误类型的 `@llvm.trap` 占着 intrinsic 名，验证器会拒绝它。
            // 挪走后才能插入正确类型的声明；不能改调专有符号自己。
            rename_incompatible_llvm_trap(module, existing);
        }
    }
    let trap = module.add_function("llvm.trap", trap_ty, None);
    debug_assert!(
        trap.as_value_ref() != dedicated.as_value_ref(),
        "llvm.trap declaration must not be the dedicated termination symbol"
    );
    trap
}

fn rename_incompatible_llvm_trap<'ctx>(module: &Module<'ctx>, function: FunctionValue<'ctx>) {
    let mut index = 0usize;
    loop {
        let name = if index == 0 {
            "albedollvm.incompatible.llvm.trap".to_string()
        } else {
            format!("albedollvm.incompatible.llvm.trap.{index}")
        };
        if module.get_function(&name).is_none() {
            function.as_global_value().set_name(&name);
            return;
        }
        index += 1;
    }
}

impl<'ctx> Terminator<'ctx> {
    /// `action` 由 `target_func` 规则决定（规则覆盖或全局默认）。
    fn new(module: &Module<'ctx>, ctx: ContextRef<'ctx>, action: PanicAction) -> Self {
        let (base_name, expected_ty, code_arg) = match action.mode {
            PanicMode::Exit => {
                let i32_ty = ctx.i32_type();
                let fn_ty = ctx.void_type().fn_type(&[i32_ty.into()], false);
                let arg = i32_ty
                    .const_int(u64::from(action.exit_code as u32), false)
                    .as_basic_value_enum();
                ("exit", fn_ty, Some(arg))
            }
            PanicMode::Trap => {
                let fn_ty = ctx.void_type().fn_type(&[], false);
                ("llvm.trap", fn_ty, None)
            }
        };

        let existing = module.get_function(base_name);
        let (callee_fn, call_ty, exit_arg, created) = match existing {
            None => {
                let f = module.add_function(base_name, expected_ty, None);
                (f, expected_ty, code_arg, true)
            }
            // 类型完全一致：复用声明，但属性只加在调用点上。
            Some(f) if f.get_type() == expected_ty => (f, expected_ty, code_arg, false),
            Some(f) => match adapt_callee_signature(f, code_arg) {
                Some((call_ty, arg)) => {
                    pdebug!(
                        TAG,
                        "已有 @{} 的类型与预期不同，按原声明签名调用以避免错误类型的直接调用。",
                        base_name
                    );
                    (f, call_ty, arg, false)
                }
                None => {
                    let f = dedicated_termination_decl(module, ctx, base_name, expected_ty);
                    pwarn!(
                        TAG,
                        "已有 @{} 且类型不兼容，改用专有定义 @{}（函数体为 llvm.trap），不再以错误函数类型调用（UB）。",
                        base_name,
                        f.get_name().to_string_lossy()
                    );
                    (f, expected_ty, code_arg, true)
                }
            },
        };

        let noreturn_attr =
            ctx.create_enum_attribute(Attribute::get_named_enum_kind_id("noreturn"), 0);
        let nounwind_attr =
            ctx.create_enum_attribute(Attribute::get_named_enum_kind_id("nounwind"), 0);
        let cold_attr = ctx.create_enum_attribute(Attribute::get_named_enum_kind_id("cold"), 0);
        // 只为我们自己创建的声明添加函数属性：已存在的声明属于模块作者。
        if created {
            for attr in [noreturn_attr, nounwind_attr, cold_attr] {
                callee_fn.add_attribute(AttributeLoc::Function, attr);
            }
        }

        // SAFETY: `callee_fn` 是当前模块中的 GlobalValue，直接获取其所属 Module 的 LLVMContextRef
        let raw_ctx =
            unsafe { LLVMGetModuleContext(LLVMGetGlobalParent(callee_fn.as_value_ref())) };

        Self {
            ctx,
            raw_ctx,
            callee_fn,
            call_ty,
            exit_arg,
            noreturn_attr,
            nounwind_attr,
            cold_attr,
        }
    }

    /// 给插入的终止调用补 `noreturn` / `nounwind` / `cold`。
    fn apply_terminate_attrs(&self, call: CallSiteValue<'ctx>) {
        for attr in [self.noreturn_attr, self.nounwind_attr, self.cold_attr] {
            call.add_attribute(AttributeLoc::Function, attr);
        }
    }

    fn args(&self) -> &[BasicValueEnum<'ctx>] {
        match &self.exit_arg {
            Some(arg) => slice::from_ref(arg),
            None => &[],
        }
    }

    fn build_terminate_call_before(&self, original: InstructionValue<'ctx>) -> CallSiteValue<'ctx> {
        let call = if matches!(
            original.get_opcode(),
            InstructionOpcode::Call | InstructionOpcode::Invoke
        ) {
            // SAFETY: `original` 是块内合法的 Call/Invoke 指令，实参匹配被调签名。
            unsafe { original.build_call_preserving_bundles(self.callee_fn, self.args(), "") }
        } else {
            // SAFETY: `original` 是当前块内存活的调用类指令，`self.callee_fn` /
            // `self.call_ty` 与模块同属当前 LLVMContext。
            unsafe { self.build_call_with_explicit_type(original) }
        };
        // 该助手沿用原调用点调用约定（如 fastcc），终止调用必须改为被调函数约定（C）。
        // SAFETY: call 是刚插入的存活调用指令，callee_fn 属于当前模块。
        unsafe {
            LLVMSetInstructionCallConv(
                call.as_value_ref(),
                LLVMGetFunctionCallConv(self.callee_fn.as_value_ref()),
            );
        }
        self.apply_terminate_attrs(call);
        call
    }

    /// 使用显式函数类型构建终止调用（用于 CallBr）。
    ///
    /// # Safety
    /// `original` 必须是当前模块中存活的 Call/Invoke/CallBr 指令，且
    /// `self.callee_fn` / `self.call_ty` 与所属模块处于同一 `LLVMContext`。
    unsafe fn build_call_with_explicit_type(
        &self,
        original: InstructionValue<'ctx>,
    ) -> CallSiteValue<'ctx> {
        // SAFETY: 调用方保证 `original` 存活且与 `self` 同属当前上下文；
        // 以下 raw 调用仅创建临时 builder/bundle 并插入单条终止调用。
        unsafe {
            let original_ref = original.as_value_ref();
            let callee_ref = self.callee_fn.as_value_ref();
            let builder = LLVMCreateBuilderInContext(self.raw_ctx);
            LLVMPositionBuilderBefore(builder, original_ref);

            let bundle_count = LLVMGetNumOperandBundles(original_ref);
            let mut bundles: Vec<LLVMOperandBundleRef> = Vec::with_capacity(bundle_count as usize);
            for index in 0..bundle_count {
                bundles.push(LLVMGetOperandBundleAtIndex(original_ref, index));
            }

            let mut raw_arg_opt = self.exit_arg.map(|arg| arg.as_value_ref());
            let (args_ptr, args_len) = match &mut raw_arg_opt {
                Some(arg_ref) => (ptr::from_mut(arg_ref), 1),
                None => (ptr::null_mut(), 0),
            };

            let bundles_ptr = if bundles.is_empty() {
                ptr::null_mut()
            } else {
                bundles.as_mut_ptr()
            };

            let call_value = LLVMBuildCallWithOperandBundles(
                builder,
                self.call_ty.as_type_ref(),
                callee_ref,
                args_ptr,
                args_len,
                bundles_ptr,
                bundle_count,
                c"".as_ptr(),
            );

            for bundle in bundles {
                LLVMDisposeOperandBundle(bundle);
            }
            LLVMDisposeBuilder(builder);
            LLVMSetInstructionCallConv(call_value, LLVMGetFunctionCallConv(callee_ref));
            CallSiteValue::new(call_value)
        }
    }

    fn build_terminate_call_at_end(&self, builder: &Builder<'ctx>) -> CallSiteValue<'ctx> {
        let meta_arg: Option<BasicMetadataValueEnum<'ctx>> = self.exit_arg.map(Into::into);
        let args: &[BasicMetadataValueEnum<'ctx>] = match &meta_arg {
            Some(arg) => slice::from_ref(arg),
            None => &[],
        };
        let call = builder
            .build_direct_call(self.callee_fn, args, "")
            .expect("build direct terminate call");
        self.apply_terminate_attrs(call);
        call
    }
}

/// 调用类指令是否以 `target` 为被调者。
fn is_direct_call_to(instruction: InstructionValue<'_>, target: FunctionValue<'_>) -> bool {
    matches!(
        instruction.get_opcode(),
        InstructionOpcode::Call | InstructionOpcode::Invoke | InstructionOpcode::CallBr
    ) &&
    // SAFETY: instruction 是存活调用类指令，target 为同一模块函数值；只读比较被调值。
    unsafe { LLVMGetCalledValue(instruction.as_value_ref()) == target.as_value_ref() }
}

/// 按基本块指令顺序收集以 `target` 为被调者的直接调用点。
///
/// Use 链表通常后插入在前。按该顺序再简单 `.rev()` 会先改写块内靠前的 call；
/// `change_to_unreachable` 随即删除同块后续指令，使后面的快照项悬空。
/// 这里只用 Use 链发现所在基本块，再按指令顺序收集。
fn collect_direct_call_sites(target: FunctionValue<'_>) -> Vec<InstructionValue<'_>> {
    let mut blocks = Vec::new();
    let mut seen = BTreeSet::new();
    let mut use_ = target.get_first_use();
    while let Some(value_use) = use_ {
        let next_use = value_use.get_next_use();
        if let Some(instruction) = value_use.get_user().as_instruction_value()
            && is_direct_call_to(instruction, target)
            && let Some(parent) = instruction.get_parent()
        {
            let key = parent.as_mut_ptr() as usize;
            if seen.insert(key) {
                blocks.push(parent);
            }
        }
        use_ = next_use;
    }

    let mut sites = Vec::new();
    for block in blocks {
        for instruction in block.get_instructions() {
            if is_direct_call_to(instruction, target) {
                sites.push(instruction);
            }
        }
    }
    sites
}

/// 同块后续是否还有调用类指令。
///
/// 有则不能 `change_to_unreachable`：它会删除后续指令，把已经改写的终止调用
/// 或尚未改写的另一处调用一起删掉，最终同块只剩一处终止调用。
fn has_subsequent_call(instruction: InstructionValue<'_>) -> bool {
    let mut next = instruction.get_next_instruction();
    while let Some(inst) = next {
        if matches!(
            inst.get_opcode(),
            InstructionOpcode::Call | InstructionOpcode::Invoke | InstructionOpcode::CallBr
        ) {
            return true;
        }
        next = inst.get_next_instruction();
    }
    false
}

fn gut_function<'ctx>(
    terminator: &Terminator<'ctx>,
    builder: &Builder<'ctx>,
    function: FunctionValue<'ctx>,
) {
    // SAFETY: 调用方已确认 function 是本模块内的已定义函数（非声明），删除函数体后
    // 符号本身仍由 Module 持有，后续会在新入口块中重建终止路径。
    unsafe {
        function.delete_body();
    }
    let entry = terminator.ctx.append_basic_block(function, "entry");
    builder.position_at_end(entry);
    terminator.build_terminate_call_at_end(builder);
    builder
        .build_unreachable()
        .expect("build unreachable after terminate call");
    function.add_attribute(AttributeLoc::Function, terminator.noreturn_attr);
    function.clear_comdat();
    function.set_dso_local(true);
    let global = function.as_global_value();
    global.set_linkage(Linkage::Internal);
    global.set_visibility(GlobalVisibility::Default);
    global.set_dll_storage_class(DLLStorageClass::Default);
}

/// 为仍需保留的 panic 外部声明创建内部终止桩，供间接引用重定向。
fn create_termination_stub<'ctx>(
    terminator: &Terminator<'ctx>,
    builder: &Builder<'ctx>,
    module: &Module<'ctx>,
    target: FunctionValue<'ctx>,
    index: usize,
) -> FunctionValue<'ctx> {
    // 跳过用户已占用的同名符号，保证桩名唯一。
    let mut index = index;
    let stub = loop {
        let name = format!("albedollvm.panic_stub.{index}");
        index += 1;
        if module.get_function(&name).is_none() {
            break module.add_function(&name, target.get_type(), Some(Linkage::Internal));
        }
    };
    let entry = terminator.ctx.append_basic_block(stub, "entry");
    builder.position_at_end(entry);
    terminator.build_terminate_call_at_end(builder);
    builder
        .build_unreachable()
        .expect("build unreachable in termination stub");
    stub.add_attribute(AttributeLoc::Function, terminator.noreturn_attr);
    stub
}

struct RedirectableUses<'ctx> {
    instructions: Vec<InstructionValue<'ctx>>,
    globals: Vec<LLVMValueRef>,
}

impl RedirectableUses<'_> {
    fn is_empty(&self) -> bool {
        self.instructions.is_empty() && self.globals.is_empty()
    }
}

/// 收集 `target` 中可被原位改写的间接引用，不修改模块或创建终止桩。
///
/// 只接受非直接调用点的指令使用与初始化器就是 `target` 的全局变量；
/// `GlobalAlias`、`ConstantExpr` 与聚合初始化器只输出 debug 日志。
fn collect_redirectable_uses<'ctx>(target: FunctionValue<'ctx>) -> RedirectableUses<'ctx> {
    let mut uses = RedirectableUses {
        instructions: Vec::new(),
        globals: Vec::new(),
    };
    let mut use_ = target.get_first_use();
    while let Some(value_use) = use_ {
        let next_use = value_use.get_next_use();
        let user = value_use.get_user();
        if let Some(instruction) = user.as_instruction_value() {
            if !is_direct_call_to(instruction, target) {
                uses.instructions.push(instruction);
            }
        } else {
            let raw = user.as_value_ref();
            // SAFETY: user 来自 target 的 Use 链，仍是当前模块内存活值。
            let global_var = unsafe { LLVMIsAGlobalVariable(raw) };
            if global_var.is_null() {
                pdebug!(
                    TAG,
                    "panic 符号的非变量全局引用（GlobalAlias / 常量表达式）未重定向。"
                );
                use_ = next_use;
                continue;
            }
            // SAFETY: raw 已确认是存活 GlobalVariable。
            let init = unsafe { LLVMGetInitializer(raw) };
            if init == target.as_value_ref() {
                uses.globals.push(raw);
            } else if !init.is_null() {
                pdebug!(
                    TAG,
                    "全局初始化器以聚合常量间接引用 panic 符号，未重定向（避免破坏常量池唯一化）。"
                );
            }
        }
        use_ = next_use;
    }
    uses
}

/// 把 `target` 的间接引用（非直接调用点、全局初始化器）重定向到内部终止桩。
///
/// 仅在存在可重定向引用时创建桩，返回重定向的引用数。
fn redirect_indirect_uses<'ctx>(
    terminator: &Terminator<'ctx>,
    builder: &Builder<'ctx>,
    module: &Module<'ctx>,
    target: FunctionValue<'ctx>,
    uses: RedirectableUses<'ctx>,
    stub_index: &mut usize,
) -> usize {
    if uses.is_empty() {
        return 0;
    }

    let stub = create_termination_stub(terminator, builder, module, target, *stub_index);
    *stub_index += 1;
    let mut redirected = 0usize;

    for inst in uses.instructions {
        // SAFETY: inst 来自 target 的 Use 链且尚未被修改，stub 属于同一模块。
        redirected += unsafe {
            replace_instruction_operand(
                inst.as_value_ref(),
                target.as_value_ref(),
                stub.as_value_ref(),
            )
        };
    }

    for global in uses.globals {
        // SAFETY: global 已确认是初始化器直接为 target 的存活 GlobalVariable。
        unsafe {
            LLVMSetInitializer(global, stub.as_value_ref());
        }
        redirected += 1;
    }

    redirected
}

pub struct RustRemovePanicPass;

impl ModulePass for RustRemovePanicPass {
    fn name(&self) -> &str {
        PASS_NAME
    }

    fn run(&mut self, module: &mut ModuleRef<'_>) -> PreservedAnalyses {
        let tag = self.name();
        let cfg = &CONFIG.rust_remove_panic;
        if !cfg.enabled {
            pdebug!(tag, module, "Pass 已在配置中禁用，跳过。");
            return PreservedAnalyses::All;
        }

        let inkwell_module = module.as_inkwell();
        let m = &*inkwell_module;
        let ctx = m.get_context();
        let mut demangle_buf = String::with_capacity(256);

        let targets: Vec<(FunctionValue<'_>, PanicAction)> = m
            .get_functions()
            .filter(|&f| {
                !(f.as_global_value().is_declaration() && f.get_first_use().is_none())
                    && is_panic_related(f, &mut demangle_buf)
            })
            .filter_map(|f| {
                // 规则可覆盖 mode / exit_code；排除规则命中时直接跳过该符号。
                let action = cfg.decide(&f.get_name().to_string_lossy(), &CONFIG.target_func)?;
                Some((f, action))
            })
            .collect();

        let has_work = targets.iter().any(|&(function, _)| {
            !function.as_global_value().is_declaration()
                || !collect_direct_call_sites(function).is_empty()
        });
        // 间接引用重定向在没有任何直接调用点时仍可能改写全局初始化器。
        if targets.is_empty() || (!has_work && !cfg.redirect_indirect) {
            if !targets.is_empty() {
                pdebug!(
                    tag,
                    module,
                    "panic 相关目标均无函数体或直接调用点，无需改写"
                );
            }
            return PreservedAnalyses::All;
        }

        pdebug!(
            tag,
            module,
            "发现 {} 个 rust panic 相关函数 (mode: {:?})",
            targets.len(),
            cfg.mode
        );

        let builder = ctx.create_builder();

        // 1. 清空已定义的 panic 函数体；naked 函数禁止插入普通调用，整体跳过。
        let mut gutted_funcs = 0usize;
        let mut naked_skipped = 0usize;
        for &(function, action) in &targets {
            if function.as_global_value().is_declaration() {
                continue;
            }
            if function_has_enum_attribute(function, "naked") {
                naked_skipped += 1;
                pdebug!(
                    tag,
                    module,
                    "跳过 naked panic 函数 {}（不能插入普通调用）。",
                    function.get_name().to_string_lossy()
                );
                continue;
            }
            let terminator = Terminator::new(m, ctx, action);
            gut_function(&terminator, &builder, function);
            gutted_funcs += 1;
        }

        // 2. 按基本块指令顺序快照后从后往前改写。靠后的 call 先改，避免
        //    `change_to_unreachable` 删掉尚未处理的同块后续调用。进入改写前先
        //    过滤掉没有 parent 或位于 naked 函数的调用点，避免无改写时创建终止符号。
        let mut replaced_calls = 0usize;
        for &(function, action) in &targets {
            let sites = collect_direct_call_sites(function);
            if sites.is_empty() {
                continue;
            }
            let eligible: Vec<_> = sites
                .into_iter()
                .filter(|instruction| {
                    let Some(parent) = instruction.get_parent() else {
                        return false;
                    };
                    if let Some(parent_fn) = parent.get_parent()
                        && function_has_enum_attribute(parent_fn, "naked")
                    {
                        pdebug!(
                            tag,
                            module,
                            "跳过 naked 函数 {} 中的 panic 调用点。",
                            parent_fn.get_name().to_string_lossy()
                        );
                        return false;
                    }
                    true
                })
                .collect();
            if eligible.is_empty() {
                continue;
            }
            let terminator = Terminator::new(m, ctx, action);
            for instruction in eligible.into_iter().rev() {
                terminator.build_terminate_call_before(instruction);
                if has_subsequent_call(instruction) && !instruction.is_terminator() {
                    // 已确认 instruction 仍有 parent，且不是终结符。
                    // 只删除本条 call，保留同块后续已改写的终止调用。
                    instruction.erase_from_basic_block();
                } else {
                    // SAFETY: instruction 是本次快照中仍有 parent 的 Call/Invoke/CallBr。
                    unsafe {
                        instruction.change_to_unreachable();
                    }
                }
                replaced_calls += 1;
            }
        }

        // 3. 可选的间接引用重定向。
        let mut redirected = 0usize;
        if cfg.redirect_indirect {
            let mut stub_index = 0usize;
            let mut work = Vec::new();
            for &(function, action) in &targets {
                // 只有外部声明需要重定向：已定义函数已被清空，间接调用会进入清空后的函数体。
                if function.as_global_value().is_declaration() {
                    let uses = collect_redirectable_uses(function);
                    if !uses.is_empty() {
                        work.push((function, action, uses));
                    }
                }
            }
            for (function, action, uses) in work {
                let terminator = Terminator::new(m, ctx, action);
                redirected += redirect_indirect_uses(
                    &terminator,
                    &builder,
                    m,
                    function,
                    uses,
                    &mut stub_index,
                );
            }
        }

        if gutted_funcs == 0 && replaced_calls == 0 && redirected == 0 {
            return PreservedAnalyses::All;
        }

        pinfo!(
            tag,
            module,
            "成功清空 {} 个 panic 函数实现，并阻断了 {} 处 panic 调用（重定向 {} 处间接引用，跳过 {} 个 naked 函数）。",
            gutted_funcs,
            replaced_calls,
            redirected,
            naked_skipped
        );
        PreservedAnalyses::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_panic_entry_matching_is_namespace_anchored() {
        for name in [
            "core::panicking::panic_fmt",
            "core::panicking::panic_bounds_check",
            "core::panicking::panic_nounwind_fmt",
            "std::panicking::begin_panic_handler",
            "std::panicking::rust_panic_with_hook",
            "__rustc::rust_begin_unwind",
            "__rustc::__rust_start_panic",
            "core::result::unwrap_failed",
            "core::option::expect_failed",
            "core::panicking::assert_failed",
            "core::slice::index::slice_error_fail",
            "core::slice::index::slice_start_index_len_fail",
            "alloc::alloc::rust_oom",
            "alloc::alloc::handle_alloc_error",
            "core::panicking::panic",
            "core::panicking::panic_fmt.llvm.12345",
            "__rust_alloc_error_handler",
            "__rust_alloc_error_handler.llvm.123",
        ] {
            assert!(is_panic_entry_name(name), "应识别为 panic 入口: {name}");
        }

        for name in [
            "demo::unwrap_failed",
            "my_crate::panicking::panic_fmt",
            "core::panicking::panic_count::increase",
            "std::panicking::panic_count::is_zero_slow_path",
            "std::panic::catch_unwind",
            "std::panic::set_hook",
            "std::thread::panicking",
            "panicking",
            "core::mem::drop",
        ] {
            assert!(!is_panic_entry_name(name), "不应识别为 panic 入口: {name}");
        }
    }
}
