// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rs2ir/mem_builtins.rs

//! 从工具链 `rust-src` 的原生 `compiler_builtins::mem` 源码构建 weak 定义 IR。

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::LazyLock;

use super::build::{cargo_command, effective_target};
use super::cache::{self, sanitize_cache_tag};
use super::project::{IrProject, resolve_build_root};
use crate::utils::conf::CONFIG;
use crate::utils::conf::rust_toolchain::RustToolchainConfig;

/// 原生 `compiler_builtins::mem` IR；进程内只编译一次。
static MEM_BUILTINS_IR: LazyLock<Result<String, String>> = LazyLock::new(compile_mem_builtins_ir);

/// 获取原生 `compiler_builtins::mem` IR（进程内缓存）。
pub(crate) fn mem_builtins_ir() -> Result<String, String> {
    MEM_BUILTINS_IR.clone()
}

fn compiler_builtins_src_dir(tc_cfg: &RustToolchainConfig) -> Result<PathBuf, String> {
    let output = Command::new("rustc")
        .arg(tc_cfg.plus_arg())
        .args(["--print", "sysroot"])
        .output()
        .map_err(|err| format!("调用 rustc --print sysroot 失败: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "rustc --print sysroot 失败 (status={}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let sysroot = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let src = PathBuf::from(sysroot)
        .join("lib/rustlib/src/rust/library/compiler-builtins/compiler-builtins/src");
    if !src.join("mem/mod.rs").is_file() {
        return Err(format!(
            "未找到 compiler-builtins 源码 {}；请安装 rust-src 组件",
            src.display()
        ));
    }
    Ok(src)
}

fn compile_mem_builtins_ir() -> Result<String, String> {
    let tc_cfg = &CONFIG.rust_toolchain;
    let cb_src = compiler_builtins_src_dir(tc_cfg)?;

    let build_dir = resolve_build_root(tc_cfg)?;
    let shared_target_dir = build_dir.join("target_cache");

    // 每个 CGU 是独立 rustc 进程，用 `.ll` 文件做跨进程磁盘缓存。
    let cache_tag = format!(
        "{}_{}",
        sanitize_cache_tag(tc_cfg.toolchain()),
        sanitize_cache_tag(effective_target(tc_cfg).as_deref().unwrap_or("host"))
    );
    // v2：compiler-builtins 改用 `unmangled-names` 后旧缓存可能为空。
    let cache_path = shared_target_dir.join(format!("mem_builtins_v2_{cache_tag}.ll"));
    if let Ok(cached) = fs::read_to_string(&cache_path)
        && !cached.trim().is_empty()
    {
        return Ok(cached);
    }

    let project = IrProject::create(tc_cfg, "mem_builtins")?;
    let src_dir = &project.src_dir;

    fs::create_dir_all(src_dir.join("mem"))
        .map_err(|err| format!("无法创建临时目录 {}: {err}", src_dir.display()))?;

    fs::copy(cb_src.join("macros.rs"), src_dir.join("macros.rs"))
        .map_err(|err| format!("复制 compiler-builtins macros.rs 失败: {err}"))?;
    let mem_src = cb_src.join("mem");
    for entry in
        fs::read_dir(&mem_src).map_err(|err| format!("读取 {} 失败: {err}", mem_src.display()))?
    {
        let entry = entry.map_err(|err| format!("读取 compiler-builtins mem 目录失败: {err}"))?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            let name = path
                .file_name()
                .ok_or_else(|| "compiler-builtins mem 文件名无效".to_owned())?;
            fs::copy(&path, src_dir.join("mem").join(name))
                .map_err(|err| format!("复制 {} 失败: {err}", path.display()))?;
        }
    }

    let cargo_toml = format!(
        r#"[package]
name = "{}"
version = "0.1.0"
edition = "2024"
[lib]
crate-type = ["staticlib"]
[features]
default = ["mem", "unmangled-names"]
mem = []
no-asm = []
mem-unaligned = []
mangled-names = []
unmangled-names = []
c = []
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
    fs::write(&project.manifest_path, cargo_toml)
        .map_err(|err| format!("写入 mem-builtins Cargo.toml 失败: {err}"))?;

    let lib_rs = r#"#![no_std]
#![no_builtins]
#![feature(cold_path)]
#![feature(linkage)]
#![feature(core_intrinsics)]
#![feature(compiler_builtins)]
#![feature(asm_experimental_arch)]
#![allow(internal_features)]
#![allow(stable_features)]
#![allow(unused_features)]
#![allow(unsafe_op_in_unsafe_fn)]

#[path = "macros.rs"]
#[macro_use]
mod macros;

mod support {
    #[inline(always)]
    pub(crate) fn cold_path() {
        core::hint::cold_path();
    }
}

pub mod mem;

use core::panic::PanicInfo;
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
"#;
    fs::write(src_dir.join("lib.rs"), lib_rs)
        .map_err(|err| format!("写入 mem-builtins lib.rs 失败: {err}"))?;

    cache::with_target_cache(&project, |project| {
        let mut cmd = cargo_command(project, tc_cfg);
        let output = cmd
            .output()
            .map_err(|err| format!("调用 cargo 编译 mem-builtins 失败: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "编译 mem-builtins IR 失败 (status={}):\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(())
    })?;

    let ir = fs::read_to_string(&project.ll_path).map_err(|err| {
        format!(
            "读取 mem-builtins IR {} 失败: {err}",
            project.ll_path.display()
        )
    })?;
    if ![
        "@memcpy", "@memmove", "@memset", "@memcmp", "@bcmp", "@strlen",
    ]
    .iter()
    .any(|symbol| ir.contains(symbol))
    {
        return Err(format!(
            "compiler-builtins::mem IR 未包含任何 mem/str 定义（toolchain={}）。\n\
             请确认该工具链的 rust-src 与 compiler-builtins 版本兼容。",
            tc_cfg.toolchain()
        ));
    }
    // ThinLTO summary writer 不接受数字匿名函数名（如 `@0`）。
    let anon = regex::Regex::new(r"@(\d+)\b")
        .map_err(|err| format!("构造 mem-builtins 匿名符号正则失败: {err}"))?;
    let ir = anon
        .replace_all(&ir, "@_albedollvm_mem_anon_$1")
        .into_owned();

    // 原子写入磁盘缓存，供后续 CGU 进程直接读取。
    let tmp_path =
        shared_target_dir.join(format!("mem_builtins_{cache_tag}.ll.tmp.{}", project.unit));
    if fs::write(&tmp_path, &ir).is_ok() {
        let _ = fs::rename(&tmp_path, &cache_path);
        let _ = fs::remove_file(&tmp_path);
    }
    Ok(ir)
}
