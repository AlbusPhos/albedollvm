// src/utils/ir_link.rs
use llvm_pass::inkwell::memory_buffer::MemoryBuffer;
use llvm_pass::inkwell::module::{Linkage, Module};
use llvm_pass::inkwell::values::AsValueRef;
use llvm_pass::llvm_sys::LLVMDLLStorageClass;
use llvm_pass::llvm_sys::core::{
    LLVMContextSetDiscardValueNames, LLVMContextShouldDiscardValueNames, LLVMGetModuleContext,
    LLVMSetDLLStorageClass,
};
use llvm_pass::llvm_sys::linker::LLVMLinkModules2;
use llvm_pass::llvm_sys::prelude::{LLVMBool, LLVMModuleRef};

/// 记录本次从外部 IR 成功导入宿主模块的新增定义符号
#[derive(Debug, Default)]
pub struct LinkedIrReport {
    pub functions: Vec<String>,
    pub globals: Vec<String>,
}

fn should_internalize_linkage(linkage: Linkage) -> bool {
    matches!(
        linkage,
        Linkage::External
            | Linkage::LinkOnceODR
            | Linkage::WeakODR
            | Linkage::LinkOnceAny
            | Linkage::WeakAny
    )
}

/// 将一段 LLVM IR 文本解析并链接到 `target_module` 中。
///
/// - `ir_str`: 完整的 LLVM IR 文本（内部会自动处理 `\0` 结尾，传入 owned `String` 可零拷贝复用）
/// - `internalize`: 是否将本次新导入的非内部符号收敛为 `Linkage::Internal` 并重置 `DLLStorageClass`
pub fn link_ir_to_module(
    target_module: &Module<'_>,
    ir_str: impl Into<String>,
    internalize: bool,
) -> Result<LinkedIrReport, String> {
    let mut ir_buf = ir_str.into();
    if ir_buf.trim().is_empty() {
        return Ok(LinkedIrReport::default());
    }

    // LLVM MemoryBuffer::create_from_memory_range 要求切片紧随字节为 '\0'
    ir_buf.push('\0');
    let ir_bytes = &ir_buf.as_bytes()[..ir_buf.len() - 1];
    let mem_buf = MemoryBuffer::create_from_memory_range(ir_bytes, "obf_ir");

    let context = target_module.get_context();
    let dst_ref: LLVMModuleRef = target_module.as_mut_ptr();

    let src_mod = unsafe {
        let ctx_ref = LLVMGetModuleContext(dst_ref);
        let prev_discard = LLVMContextShouldDiscardValueNames(ctx_ref);
        if prev_discard != 0 {
            LLVMContextSetDiscardValueNames(ctx_ref, 0);
        }
        let parse_res = context.create_module_from_ir(mem_buf);
        if prev_discard != 0 {
            LLVMContextSetDiscardValueNames(ctx_ref, prev_discard);
        }
        parse_res.map_err(|err| format!("解析临时 IR 模块失败: {}", err))?
    };

    // 剥离调试元数据并同步目标三元组与数据布局
    src_mod.strip_debug_info();
    src_mod.set_triple(&target_module.get_triple());
    src_mod.set_data_layout(&target_module.get_data_layout());

    let mut report = LinkedIrReport::default();
    if internalize {
        for func in src_mod.get_functions() {
            if func.count_basic_blocks() > 0 && should_internalize_linkage(func.get_linkage()) {
                if let Ok(name) = func.get_name().to_str() {
                    if target_module
                        .get_function(name)
                        .is_none_or(|f| f.count_basic_blocks() == 0)
                    {
                        report.functions.push(name.to_owned());
                    }
                }
            }
        }
        for gv in src_mod.get_globals() {
            if gv.get_initializer().is_some() && should_internalize_linkage(gv.get_linkage()) {
                if let Ok(name) = gv.get_name().to_str() {
                    if target_module
                        .get_global(name)
                        .is_none_or(|g| g.get_initializer().is_none())
                    {
                        report.globals.push(name.to_owned());
                    }
                }
            }
        }
    }

    unsafe {
        let src_ref: LLVMModuleRef = src_mod.as_mut_ptr();
        // LLVMLinkModules2 会接管并销毁 src_ref，必须 forget 避免 inkwell Drop 二次释放
        std::mem::forget(src_mod);
        let link_err: LLVMBool = LLVMLinkModules2(dst_ref, src_ref);
        if link_err != 0 {
            return Err("LLVMLinkModules2 链接到宿主模块失败".to_owned());
        }
    }

    if internalize {
        for name in &report.functions {
            if let Some(func) = target_module.get_function(name) {
                func.set_linkage(Linkage::Internal);
                unsafe {
                    LLVMSetDLLStorageClass(
                        func.as_value_ref(),
                        LLVMDLLStorageClass::LLVMDefaultStorageClass,
                    );
                }
            }
        }
        for name in &report.globals {
            if let Some(gv) = target_module.get_global(name) {
                gv.set_linkage(Linkage::Internal);
                unsafe {
                    LLVMSetDLLStorageClass(
                        gv.as_value_ref(),
                        LLVMDLLStorageClass::LLVMDefaultStorageClass,
                    );
                }
            }
        }
    }

    Ok(report)
}
