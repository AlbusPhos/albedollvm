// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rs2ir/mod.rs

//! 通用 Rust → LLVM IR 编译基础设施：临时 Cargo 工程、分配器策略、缓存与并发编排。

mod allocator;
mod build;
mod cache;
mod mem_builtins;
mod project;

use crate::utils::conf::CONFIG;
use crate::{pdebug, pwarn};

pub(crate) use mem_builtins::mem_builtins_ir;

/// 当前 rs2ir 实际使用的编译 target（`OLLVM_TEST_TARGET` 优先于配置 target；None 表示宿主）。
pub(crate) fn effective_target_triple() -> Option<String> {
    build::effective_target(&CONFIG.rust_toolchain)
}

const TAG: &str = "RS2IR";

/// 将 Rust 函数源码数组按配置的分配器策略编译为 LLVM IR。
pub(crate) fn to_ir<S: AsRef<str>>(fns: &[S]) -> Result<String, String> {
    compile_ir_unit(fns, "")
}

/// 同 [`to_ir`]，但追加 `extra_deps`（TOML 片段）。
/// 额外依赖按稳定 FNV-1a 64 哈希使用独立的 `Cargo.lock` 缓存标签。
pub(crate) fn compile_ir_unit<S: AsRef<str>>(
    fns: &[S],
    extra_deps: &str,
) -> Result<String, String> {
    if fns.is_empty() {
        let msg = "待编译的 Rust 函数列表不能为空".to_string();
        pwarn!(TAG, "{}", msg);
        return Err(msg);
    }

    let tc_cfg = &CONFIG.rust_toolchain;
    let (deps_base, lib_header, alloc_tag_base) = allocator::build_allocator_parts(tc_cfg);
    let (deps, alloc_tag) = if extra_deps.is_empty() {
        (deps_base, alloc_tag_base.to_owned())
    } else {
        (
            format!("{deps_base}\n{extra_deps}"),
            format!("{alloc_tag_base}-x{}", cache::extra_deps_hash(extra_deps)),
        )
    };

    let project = project::IrProject::create(tc_cfg, "ir_unit").map_err(|msg| {
        pwarn!(TAG, "{}", msg);
        msg
    })?;
    let lock_cache_path = cache::cargo_lock_cache_path(&project.shared_target_dir, &alloc_tag);

    let cargo_toml = format!(
        r#"[package]
name = "{}"
version = "0.1.0"
edition = "2024"
[workspace]
[lib]
crate-type = ["staticlib"]
[dependencies]
{deps}
[profile.release]
debug = 0
opt-level = 3
lto = true
codegen-units = 1
panic = "abort"
incremental = false
"#,
        project.unit
    );
    project.write_manifest(&cargo_toml).map_err(|msg| {
        pwarn!(TAG, "{}", msg);
        msg
    })?;

    let total_fn_len: usize = fns.iter().map(|f| f.as_ref().len() + 1).sum();
    let mut code = String::with_capacity(lib_header.len() + total_fn_len);
    code.push_str(&lib_header);
    for f in fns {
        code.push_str(f.as_ref());
        code.push('\n');
    }
    project.write_lib_rs(&code).map_err(|msg| {
        pwarn!(TAG, "{}", msg);
        msg
    })?;

    cache::with_target_cache(&project, |project| {
        let restored_lock = cache::restore_cargo_lock(project, &lock_cache_path);

        pdebug!(
            TAG,
            "开始编译临时 IR 单元: {} (toolchain={},allocator={})",
            project.unit,
            tc_cfg.toolchain(),
            alloc_tag
        );

        let run_build = |locked: bool| -> Result<(), String> {
            let mut cmd = build::cargo_command(project, tc_cfg, locked);
            let output = build::run_command_with_timeout(&mut cmd, build::COMMAND_TIMEOUT)
                .map_err(|err| {
                    format!(
                        "调用 cargo ({}, locked={}) 失败: {}",
                        tc_cfg.plus_arg(),
                        locked,
                        err
                    )
                })?;
            if !output.status.success() {
                return Err(format!(
                    "编译临时 IR 单元 {} 失败 (status={}, locked={}):\n{}",
                    project.unit,
                    output.status,
                    locked,
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            Ok(())
        };

        if restored_lock {
            if let Err(first_err) = run_build(true) {
                pwarn!(
                    TAG,
                    "锁缓存 {} 恢复后带 --locked 构建失败，清理失效锁缓存并去掉 --locked 重试重建: {}",
                    lock_cache_path.display(),
                    first_err
                );
                cache::invalidate_cargo_lock_cache(project, &lock_cache_path);
                if let Err(retry_err) = run_build(false) {
                    pwarn!(TAG, "{}", retry_err);
                    return Err(retry_err);
                }
            }
        } else if let Err(err) = run_build(false) {
            pwarn!(TAG, "{}", err);
            return Err(err);
        }

        cache::persist_cargo_lock(project, &alloc_tag, &lock_cache_path);
        Ok(())
    })?;

    match std::fs::read_to_string(&project.ll_path) {
        Ok(ir) => {
            pdebug!(
                TAG,
                "成功生成 LLVM IR: {} (bytes={})",
                project.ll_path.display(),
                ir.len()
            );
            Ok(ir)
        }
        Err(err) => {
            let msg = format!(
                "读取生成的 IR 文件 {} 失败: {}",
                project.ll_path.display(),
                err
            );
            pwarn!(TAG, "{}", msg);
            Err(msg)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::stubs::{ResolveFailure, resolve_sym_multi, slice2fn};
    use super::to_ir;

    #[test]
    fn test_to_ir_end_to_end() {
        let (fn_code, fn_name, _) = slice2fn(b"secret_ke7y_12345\0", 1, true);
        let raw_fn = r#"
#[inline(never)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn straaa(out_buf: *mut u8, buf_len: usize) -> i32 {
    if out_buf.is_null() || buf_len < 4 {
        return -1;
    }
    let tmp = obfstr2::b1!(b"test");
    unsafe {
        core::ptr::copy_nonoverlapping(tmp.as_ptr(), out_buf, 4);
    }
    0
}
"#;
        let ir = to_ir(&[fn_code.as_str(), raw_fn]).expect("应当成功生成 LLVM IR");
        assert!(
            ir.contains(&fn_name),
            "生成的 LLVM IR 应当包含导出函数符号 {}",
            fn_name
        );
        assert!(
            ir.contains("straaa"),
            "生成的 LLVM IR 应当包含导出函数符号 straaa"
        );
    }

    #[test]
    fn test_to_ir_concurrent() {
        std::thread::scope(|s| {
            let mut handles = Vec::new();
            for i in 0..4 {
                handles.push(s.spawn(move || {
                    let payload = format!("concurrent_secret_{i}\0");
                    let (fn_code, fn_name, _) = slice2fn(payload.as_bytes(), 1, i % 2 == 0);
                    let ir = to_ir(&[fn_code.as_str()]).expect("并发生成 LLVM IR 应当成功");
                    assert!(
                        ir.contains(&fn_name),
                        "线程 {i} 生成的 IR 应当包含符号 {fn_name}"
                    );
                }));
            }
            for h in handles {
                h.join().expect("工作线程不应发生 panic");
            }
        });
    }

    #[test]
    fn test_level_zero_all_widths_to_ir() {
        let units = [
            slice2fn(&[0x00u8, 0x01, 0xff], 0, false),
            slice2fn(&[0x1234u16, 0xabcd], 0, true),
            slice2fn(&[0xDEAD_BEEFu32], 0, false),
            slice2fn(&[0x0123_4567_89AB_CDEFu64], 0, true),
            slice2fn(&[0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210u128], 0, false),
            slice2fn(&[0x41u8, 0x42], 1, true),
        ];
        let fns: Vec<&str> = units.iter().map(|(code, _, _)| code.as_str()).collect();
        let ir = to_ir(&fns).expect("0 档与 1 档混合的全位宽函数应当成功编译");
        for (_, fn_name, _) in &units {
            assert!(ir.contains(fn_name), "生成的 IR 缺少符号 {fn_name}");
        }
    }

    #[test]
    fn test_resolve_sym_multi_to_ir() {
        let (code1, name1) =
            resolve_sym_multi(&["foo\0", "_foo@12"], 1, ResolveFailure::PrintAndTrap);
        let ir1 = to_ir(&[code1.as_str()]).expect("多候选解析桩应当成功编译");
        assert!(ir1.contains(&name1), "生成的 IR 缺少解析桩 {name1}");

        let (code0, name0) = resolve_sym_multi(&["\x01bar", "bar"], 0, ResolveFailure::ReturnNull);
        let ir0 = to_ir(&[code0.as_str()]).expect("0 档多候选解析桩应当成功编译");
        assert!(ir0.contains(&name0), "生成的 IR 缺少解析桩 {name0}");
    }

    #[test]
    fn test_all_widths_to_ir() {
        let units = [
            slice2fn(&[0x41u8, 0x42, 0x43], 1, true),
            slice2fn(&[0x0041u16, 0x0000, 0x4E2D], 1, false),
            slice2fn(&[0xDEAD_BEEFu32, 0xCAFE_BABE], 1, true),
            slice2fn(&[0x0123_4567_89AB_CDEFu64], 1, false),
            slice2fn(&[0x0123_4567_89AB_CDEF_FEDC_BA98_7654_3210u128], 1, true),
        ];

        let fns: Vec<&str> = units.iter().map(|(code, _, _)| code.as_str()).collect();
        let ir = to_ir(&fns).expect("全位宽转换函数应当成功编译为 LLVM IR");
        for (_, fn_name, _) in &units {
            assert!(ir.contains(fn_name), "生成的 IR 缺少符号 {fn_name}");
        }
    }
}
