// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rs2ir/mod.rs

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

use lib_unknown::rand::core::random;

use crate::utils::conf::{
    CONFIG,
    rust_toolchain::{Allocator, RustToolchainConfig},
};
use crate::{pdebug, pwarn};

const TAG: &str = "RS2IR";
static C: AtomicUsize = AtomicUsize::new(0);
/// 原生 `compiler_builtins::mem` IR；进程内只编译一次。
static MEM_BUILTINS_IR: LazyLock<Result<String, String>> = LazyLock::new(compile_mem_builtins_ir);
/// `basic_block_split` 不透明谓词桩 IR；进程内只编译一次。
static BBS_PREDICATES_IR: LazyLock<Result<String, String>> =
    LazyLock::new(compile_bbs_predicates_ir);
/// 串行化共享 `target_cache` 的编译与清理。
static TARGET_CACHE_LOCK: Mutex<()> = Mutex::new(());

// 直接依赖 lib-unknown-sys，避免 lib-unknown facade 的默认特性进入临时 crate。
const DEFAULT_DEP: &str = r#"
obfstr2 = { version = "0.7", features = ["force_heap"] }
obfstr = "0.4.6"
lib-unknown-sys = { version = "0.7.2", default-features = false, features = ["sys-unix", "sys-win", "sys-auto-open", "sys-cache-64"] }
"#;

/// 临时 IR 工程的实际编译 target。
fn effective_target(tc_cfg: &RustToolchainConfig) -> Option<String> {
    if let Ok(value) = std::env::var("OLLVM_TEST_TARGET") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    tc_cfg.target().map(ToOwned::to_owned)
}

/// 生成分配器相关的依赖、`lib.rs` 头部与锁缓存标签。
fn build_allocator_parts(tc_cfg: &RustToolchainConfig) -> (String, String, &'static str) {
    match tc_cfg.allocator() {
        Allocator::Talc => {
            let heap_size = tc_cfg.talc_heap_size();
            let deps = format!("{DEFAULT_DEP}\ntalc = \"5.1.1\"\nspinning_top = \"0.3\"");
            let header = format!(
                r#"#![no_std]
#![cfg(not(test))]
extern crate alloc;
use core::panic::PanicInfo;
use spinning_top::RawSpinlock;
use talc::{{DefaultBinning, TalcLock, min_first_heap_size, source::Claim}};
const __TALC_HEAP_SIZE: usize = min_first_heap_size::<DefaultBinning>() + {heap_size};
#[global_allocator]
static __GLOBAL_ALLOCATOR: TalcLock<RawSpinlock, Claim> = TalcLock::new(unsafe {{
    static mut __INITIAL_HEAP: [u8; __TALC_HEAP_SIZE] = [0; __TALC_HEAP_SIZE];
    Claim::array(&raw mut __INITIAL_HEAP)
}});
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {{
    loop {{}}
}}
"#
            );
            (deps, header, "talc")
        }
        Allocator::Libc => {
            let deps = format!("{DEFAULT_DEP}\nlibc_alloc = \"1.0\"");
            let header = r#"#![no_std]
#![cfg(not(test))]
extern crate alloc;
use core::panic::PanicInfo;
#[global_allocator]
static __GLOBAL_ALLOCATOR: libc_alloc::LibcAlloc = libc_alloc::LibcAlloc;
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
"#
            .to_owned();
            (deps, header, "libc")
        }
        Allocator::Std => {
            let deps = DEFAULT_DEP.to_owned();
            let header = r#"#![cfg(not(test))]
extern crate alloc;
"#
            .to_owned();
            (deps, header, "std")
        }
    }
}

/// 支持多态数组混淆的基元位宽描述
pub trait ObfElement: Copy + std::fmt::LowerHex {
    const TYPE_NAME: &'static str;
    const MACRO_PREFIX: &'static str;
    const SYMBOL_TAG: &'static str;

    /// 将元素追加为 `obfstr::obfbytes!` 所需的小端字节
    fn append_le_bytes(self, out: &mut Vec<u8>);
}

impl ObfElement for u8 {
    const TYPE_NAME: &'static str = "u8";
    const MACRO_PREFIX: &'static str = "b";
    const SYMBOL_TAG: &'static str = "bytes";

    fn append_le_bytes(self, out: &mut Vec<u8>) {
        out.push(self);
    }
}

impl ObfElement for u16 {
    const TYPE_NAME: &'static str = "u16";
    const MACRO_PREFIX: &'static str = "w";
    const SYMBOL_TAG: &'static str = "words";

    fn append_le_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

impl ObfElement for u32 {
    const TYPE_NAME: &'static str = "u32";
    const MACRO_PREFIX: &'static str = "d";
    const SYMBOL_TAG: &'static str = "dwords";

    fn append_le_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

impl ObfElement for u64 {
    const TYPE_NAME: &'static str = "u64";
    const MACRO_PREFIX: &'static str = "q";
    const SYMBOL_TAG: &'static str = "qwords";

    fn append_le_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

impl ObfElement for u128 {
    const TYPE_NAME: &'static str = "u128";
    const MACRO_PREFIX: &'static str = "dq";
    const SYMBOL_TAG: &'static str = "dqwords";

    fn append_le_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }
}

/// 将任意支持位宽的切片统一格式化为 `[0x..,0x..]` 数组字面量
pub fn to_array_literal<T: std::fmt::LowerHex>(items: &[T]) -> String {
    let mut lit = String::with_capacity(items.len() * 6 + 2);
    lit.push('[');
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            lit.push(',');
        }
        let _ = write!(lit, "0x{item:x}");
    }
    lit.push(']');
    lit
}

/// 生成多态数组解密函数。
///
/// `level == 0` 使用 `obfstr::obfbytes!`，`1..=3` 使用 `obfstr2` 宽元素宏。
/// `lazy == true` 返回 `fn() -> *const T`（`obfstr2::lazy::OnceLock` 堆驻留）；
/// `lazy == false` 返回 `fn(out_buf: *mut T, buf_len: usize) -> i32`。
pub fn slice2fn<T: ObfElement>(items: &[T], level: u8, lazy: bool) -> (String, String, bool) {
    let c = C.fetch_add(1, Ordering::Relaxed);
    let tag = T::SYMBOL_TAG;
    let ty = T::TYPE_NAME;
    let func = format!("_llvm_{tag}_{c}_{}", random::<usize>());
    let len = items.len();
    let mut code = String::with_capacity(720 + items.len() * 8);

    if level == 0 {
        let mut bytes = Vec::with_capacity(items.len() * 16);
        for item in items {
            item.append_le_bytes(&mut bytes);
        }
        let byte_lit = to_array_literal(&bytes);
        if lazy {
            let aligned = format!("__Obfstr0Aligned_{func}");
            let _ = write!(
                code,
                r#"
#[repr(C, align(16))]
struct {aligned} {{
    data: [{ty}; {len}],
}}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {func}() -> *const {ty} {{
    static S: obfstr2::lazy::OnceLock<alloc::boxed::Box<{aligned}>> =
        obfstr2::lazy::OnceLock::new();
    S.call_once(|| {{
        obfstr::obfbytes!(let raw = &{byte_lit};);
        let mut data = [{ty}::default(); {len}];
        let mut src = raw.chunks_exact(core::mem::size_of::<{ty}>());
        for item in &mut data {{
            let Some(chunk) = src.next() else {{
                return alloc::boxed::Box::new({aligned} {{ data }});
            }};
            let Ok(bytes) = <[u8; core::mem::size_of::<{ty}>()]>::try_from(chunk) else {{
                return alloc::boxed::Box::new({aligned} {{ data }});
            }};
            *item = {ty}::from_le_bytes(bytes);
        }}
        alloc::boxed::Box::new({aligned} {{ data }})
    }}).data.as_ptr()
}}
"#
            );
        } else {
            let _ = write!(
                code,
                r#"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {func}(out_buf: *mut {ty}, buf_len: usize) -> i32 {{
    if out_buf.is_null() || buf_len < {len} {{
        return -1;
    }}
    obfstr::obfbytes!(let raw = &{byte_lit};);
    let mut src = raw.chunks_exact(core::mem::size_of::<{ty}>());
    unsafe {{
        for idx in 0..{len} {{
            let Some(chunk) = src.next() else {{
                return -1;
            }};
            let Ok(bytes) = <[u8; core::mem::size_of::<{ty}>()]>::try_from(chunk) else {{
                return -1;
            }};
            out_buf.add(idx).write({ty}::from_le_bytes(bytes));
        }}
    }}
    0
}}
"#
            );
        }
    } else {
        let macro_prefix = T::MACRO_PREFIX;
        let array_lit = to_array_literal(items);
        if lazy {
            let _ = write!(
                code,
                r#"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {func}() -> *const {ty} {{
    static S: obfstr2::lazy::OnceLock<obfstr2::types::buffer::HeapBuffer<{ty}, {len}>> =
        obfstr2::lazy::OnceLock::new();
    S.call_once(|| obfstr2::{macro_prefix}{level}!({array_lit})).as_ptr()
}}
"#
            );
        } else {
            let _ = write!(
                code,
                r#"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {func}(out_buf: *mut {ty}, buf_len: usize) -> i32 {{
    if out_buf.is_null() || buf_len < {len} {{
        return -1;
    }}
    let tmp = obfstr2::{macro_prefix}{level}!({array_lit});
    unsafe {{
        core::ptr::copy_nonoverlapping(
            tmp.as_ptr().cast::<u8>(),
            out_buf.cast::<u8>(),
            {len} * core::mem::size_of::<{ty}>(),
        );
    }}
    0
}}
"#
            );
        }
    }
    (code, func, lazy)
}

/// 生成支持多候选名回退的动态符号解析桩源码（候选顺序依次尝试）。
pub fn resolve_sym_multi<S: AsRef<str>>(syms: &[S], level: u8) -> (String, String) {
    let mut candidates: Vec<Vec<u8>> = Vec::with_capacity(syms.len());
    for sym in syms {
        let raw_sym = sym.as_ref();
        let clean_sym = raw_sym
            .strip_prefix('\x01')
            .unwrap_or(raw_sym)
            .split('\0')
            .next()
            .unwrap_or("");
        if clean_sym.is_empty() {
            continue;
        }
        let mut bytes = Vec::with_capacity(clean_sym.len() + 1);
        bytes.extend_from_slice(clean_sym.as_bytes());
        bytes.push(0);
        if !candidates.iter().any(|existing| existing == &bytes) {
            candidates.push(bytes);
        }
    }

    if candidates.is_empty() {
        return (String::new(), String::new());
    }

    let c = C.fetch_add(1, Ordering::Relaxed);
    let resolver_fn = format!("_llvm_resolve_{c}_{}", random::<usize>());
    let count = candidates.len();
    let lits: Vec<String> = candidates.iter().map(|b| to_array_literal(b)).collect();
    let lens: Vec<usize> = candidates.iter().map(Vec::len).collect();

    let mut code = String::with_capacity(1024 + lits.iter().map(String::len).sum::<usize>());
    let _ = writeln!(
        code,
        r#"
#[inline(never)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn {resolver_fn}() -> *const () {{
    static CACHE: core::sync::atomic::AtomicPtr<()> =
        core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());
    let cached = CACHE.load(core::sync::atomic::Ordering::Acquire);
    if !cached.is_null() {{
        return cached;
    }}"#
    );

    if level == 0 {
        for (idx, lit) in lits.iter().enumerate() {
            let _ = writeln!(code, "    obfstr::obfbytes!(let raw_{idx} = &{lit};);");
        }
    } else {
        let lv = level.clamp(1, 3);
        for (idx, lit) in lits.iter().enumerate() {
            let _ = writeln!(code, "    let tmp_{idx} = obfstr2::b{lv}!({lit});");
        }
    }

    let _ = writeln!(code, "    let candidates: [&core::ffi::CStr; {count}] = [");
    if level == 0 {
        for idx in 0..count {
            let _ = writeln!(
                code,
                "        unsafe {{ core::ffi::CStr::from_bytes_with_nul_unchecked(raw_{idx}) }},"
            );
        }
    } else {
        for (idx, len) in lens.iter().enumerate() {
            let _ = writeln!(
                code,
                "        unsafe {{ core::ffi::CStr::from_bytes_with_nul_unchecked(\
core::slice::from_raw_parts(tmp_{idx}.as_ptr(), {len})) }},"
            );
        }
    }

    let _ = write!(
        code,
        r#"    ];
    let addr = 'resolve: loop {{
        for cstr in candidates {{
            if let Some(addr) = unsafe {{ lib_unknown_sys::resolve::<*const ()>(cstr) }} {{
                break 'resolve addr;
            }}
        }}
        break 'resolve core::ptr::null()
    }};
    CACHE.store(addr as *mut (), core::sync::atomic::Ordering::Release);
    addr
}}
"#
    );

    (code, resolver_fn)
}

/// 将工具链 `rust-src` 中原生的 `compiler_builtins::mem` 实现编译为 weak 定义 IR。
/// 需要 nightly 与 `rust-src`。
pub fn mem_builtins_ir() -> Result<String, String> {
    MEM_BUILTINS_IR.clone()
}

/// `basic_block_split` 不透明谓词桩的强度层级（与 `lib-unknown-opaque` 的三层模块对应）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BbsPredicateTier {
    /// fast 层（4 个谓词，~10~120ns）
    Fast,
    /// medium 层（4 个谓词，~60~1000ns）
    Medium,
    /// heavy 层（2 个谓词，~1.2~4.5µs）
    Heavy,
}

/// 一条不透明谓词桩的规格。
#[derive(Debug, Clone, Copy)]
pub struct BbsPredicateSpec {
    /// 链接进目标模块后的外部符号名（`extern "C"` 导出）
    pub name: &'static str,
    /// 强度层级
    pub tier: BbsPredicateTier,
    /// `lib_unknown_opaque::calc::…` 内的计算函数全路径（返回掩码令牌，恒真构造）
    pub calc_fn: &'static str,
}

/// 全部不透明谓词桩规格（fast ×4、medium ×4、heavy ×2）。
/// 直调 `calc::*` 以避免 `opaque_true!` 宏按文本种子固定选择同一谓词。
pub const BBS_PREDICATES: &[BbsPredicateSpec] = &[
    BbsPredicateSpec {
        name: "_llvm_bbs_pred_mba_identity",
        tier: BbsPredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::t_mba_identity",
    },
    BbsPredicateSpec {
        name: "_llvm_bbs_pred_fib_gcd_identity",
        tier: BbsPredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::f_fib_gcd_identity",
    },
    BbsPredicateSpec {
        name: "_llvm_bbs_pred_odd_square_mod8",
        tier: BbsPredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::t_odd_square_mod8",
    },
    BbsPredicateSpec {
        name: "_llvm_bbs_pred_pell_equation",
        tier: BbsPredicateTier::Fast,
        calc_fn: "lib_unknown_opaque::calc::fast::f_pell_equation",
    },
    BbsPredicateSpec {
        name: "_llvm_bbs_pred_kaprekar_6174",
        tier: BbsPredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::t_kaprekar_6174",
    },
    BbsPredicateSpec {
        name: "_llvm_bbs_pred_collatz_convergence",
        tier: BbsPredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::f_collatz_convergence",
    },
    BbsPredicateSpec {
        name: "_llvm_bbs_pred_lagrange_four_squares",
        tier: BbsPredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::t_lagrange_four_squares",
    },
    BbsPredicateSpec {
        name: "_llvm_bbs_pred_two_squares_4k3",
        tier: BbsPredicateTier::Medium,
        calc_fn: "lib_unknown_opaque::calc::medium::f_two_squares_4k3",
    },
    BbsPredicateSpec {
        name: "_llvm_bbs_pred_adjacent_cubic_primes",
        tier: BbsPredicateTier::Heavy,
        calc_fn: "lib_unknown_opaque::calc::heavy::t_adjacent_cubic_primes",
    },
    BbsPredicateSpec {
        name: "_llvm_bbs_pred_goldbach_even_split",
        tier: BbsPredicateTier::Heavy,
        calc_fn: "lib_unknown_opaque::calc::heavy::f_goldbach_even_split",
    },
];

/// 谓词桩临时工程额外依赖（facade 0.7 未发布该子 crate）。
const BBS_PREDICATE_DEP: &str =
    r#"lib-unknown-opaque = { version = "0.8.1", default-features = false }"#;

/// 生成 `basic_block_split` 的不透明谓词桩 LLVM IR（进程内缓存）。
pub fn bbs_predicates_ir() -> Result<String, String> {
    BBS_PREDICATES_IR.clone()
}

fn compile_bbs_predicates_ir() -> Result<String, String> {
    let mut fn_codes: Vec<String> = Vec::with_capacity(BBS_PREDICATES.len());
    for spec in BBS_PREDICATES {
        fn_codes.push(format!(
            r#"#[inline(always)]
#[unsafe(no_mangle)]
pub extern "C" fn {name}(x: u64) -> bool {{
    lib_unknown_opaque::verify({calc_fn}(x, false)).map(|(b, _)| b).unwrap_or(false)
}}"#,
            name = spec.name,
            calc_fn = spec.calc_fn,
        ));
    }
    compile_ir_unit(&fn_codes, BBS_PREDICATE_DEP)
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

    let pid = std::process::id();
    let c = C.fetch_add(1, Ordering::Relaxed);
    let raw_build_dir = Path::new(tc_cfg.target_dir());
    fs::create_dir_all(raw_build_dir)
        .map_err(|err| format!("无法创建构建根目录 {}: {err}", raw_build_dir.display()))?;
    let build_dir = fs::canonicalize(raw_build_dir)
        .map_err(|err| format!("无法解析构建目录 {}: {err}", raw_build_dir.display()))?;

    let unit = format!("mem_builtins_{pid}_{c}_{}", random::<usize>());
    let poj = build_dir.join(&unit);
    let src_dir = poj.join("src");
    let manifest_path = poj.join("Cargo.toml");
    let ll_path = poj.join("out.ll");
    let shared_target_dir = build_dir.join("target_cache");

    // 每个 CGU 是独立 rustc 进程，用 `.ll` 文件做跨进程磁盘缓存。
    let cache_tag = format!(
        "{}_{}",
        tc_cfg
            .toolchain()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>(),
        effective_target(tc_cfg)
            .as_deref()
            .unwrap_or("host")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
    );
    // v2：compiler-builtins 改用 `unmangled-names` 后旧缓存可能为空。
    let cache_path = shared_target_dir.join(format!("mem_builtins_v2_{cache_tag}.ll"));
    if let Ok(cached) = fs::read_to_string(&cache_path)
        && !cached.trim().is_empty()
    {
        return Ok(cached);
    }

    fs::create_dir_all(src_dir.join("mem"))
        .map_err(|err| format!("无法创建临时目录 {}: {err}", src_dir.display()))?;
    let _poj_cleanup = PojCleanupGuard { poj_dir: &poj };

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
name = "{unit}"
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
"#
    );
    fs::write(&manifest_path, cargo_toml)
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

    let effective_target = effective_target(tc_cfg);
    let release_dir = match effective_target.as_deref() {
        Some(triple) => shared_target_dir.join(triple).join("release"),
        None => shared_target_dir.join("release"),
    };

    let mut cmd = Command::new("cargo");
    cmd.arg(tc_cfg.plus_arg())
        .arg("rustc")
        .arg("--release")
        .arg("--manifest-path")
        .arg(&manifest_path);
    if let Some(triple) = effective_target.as_deref() {
        cmd.arg("--target").arg(triple);
    }
    cmd.arg("--")
        .arg(format!("--emit=llvm-ir={}", ll_path.display()));
    cmd.current_dir(&poj)
        .env("CARGO_TARGET_DIR", &shared_target_dir)
        .env("CARGO_INCREMENTAL", "0")
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTC")
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .env_remove("CARGO_MAKEFLAGS");

    {
        let _lock = TARGET_CACHE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _target_cleanup = TargetCleanupGuard {
            release_dir: &release_dir,
            unit_prefix: &unit,
        };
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
    }

    let ir = fs::read_to_string(&ll_path)
        .map_err(|err| format!("读取 mem-builtins IR {} 失败: {err}", ll_path.display()))?;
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
    let tmp_path = shared_target_dir.join(format!("mem_builtins_{cache_tag}.ll.tmp.{pid}_{c}"));
    if fs::write(&tmp_path, &ir).is_ok() {
        let _ = fs::rename(&tmp_path, &cache_path);
        let _ = fs::remove_file(&tmp_path);
    }
    Ok(ir)
}

/// 将 Rust 函数源码数组按配置的分配器策略编译为 LLVM IR。
pub fn to_ir<S: AsRef<str>>(fns: &[S]) -> Result<String, String> {
    compile_ir_unit(fns, "")
}

/// 同 [`to_ir`]，但追加 `extra_deps`（TOML 片段）。
/// 额外依赖使用独立的 `Cargo.lock` 缓存标签，避免污染共享锁缓存。
fn compile_ir_unit<S: AsRef<str>>(fns: &[S], extra_deps: &str) -> Result<String, String> {
    if fns.is_empty() {
        let msg = "待编译的 Rust 函数列表不能为空".to_string();
        pwarn!(TAG, "{}", msg);
        return Err(msg);
    }

    let pid = std::process::id();
    let c = C.fetch_add(1, Ordering::Relaxed);
    let tc_cfg = &CONFIG.rust_toolchain;
    let (deps_base, lib_header, alloc_tag_base) = build_allocator_parts(tc_cfg);
    let (deps, alloc_tag) = if extra_deps.is_empty() {
        (deps_base, alloc_tag_base.to_owned())
    } else {
        (
            format!("{deps_base}\n{extra_deps}"),
            format!("{alloc_tag_base}-x"),
        )
    };

    let raw_build_dir = Path::new(tc_cfg.target_dir());
    if let Err(err) = fs::create_dir_all(raw_build_dir) {
        let msg = format!("无法创建构建根目录 {}: {}", raw_build_dir.display(), err);
        pwarn!(TAG, "{}", msg);
        return Err(msg);
    }

    let build_dir = fs::canonicalize(raw_build_dir).map_err(|err| {
        let msg = format!(
            "无法解析构建目录绝对路径 {}: {}",
            raw_build_dir.display(),
            err
        );
        pwarn!(TAG, "{}", msg);
        msg
    })?;

    let unit = format!("ir_unit_{pid}_{c}_{}", random::<usize>());
    let poj = build_dir.join(&unit);
    let src_dir = poj.join("src");
    let manifest_path = poj.join("Cargo.toml");
    let ll_path = poj.join("out.ll");
    let shared_target_dir = build_dir.join("target_cache");
    let lock_cache_path = shared_target_dir.join(format!("Cargo.lock.{alloc_tag}.cache"));

    if let Err(err) = fs::create_dir_all(&src_dir) {
        let msg = format!("无法创建临时工程目录 {}: {}", src_dir.display(), err);
        pwarn!(TAG, "{}", msg);
        return Err(msg);
    }

    let _poj_cleanup = PojCleanupGuard { poj_dir: &poj };

    let cargo_toml = format!(
        r#"[package]
name = "{unit}"
version = "0.1.0"
edition = "2024"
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
"#
    );
    if let Err(err) = fs::write(&manifest_path, cargo_toml) {
        let msg = format!("写入 Cargo.toml 失败: {}", err);
        pwarn!(TAG, "{}", msg);
        return Err(msg);
    }

    let total_fn_len: usize = fns.iter().map(|f| f.as_ref().len() + 1).sum();
    let mut code = String::with_capacity(lib_header.len() + total_fn_len);
    code.push_str(&lib_header);
    for f in fns {
        code.push_str(f.as_ref());
        code.push('\n');
    }
    if let Err(err) = fs::write(src_dir.join("lib.rs"), code) {
        let msg = format!("写入 src/lib.rs 失败: {}", err);
        pwarn!(TAG, "{}", msg);
        return Err(msg);
    }

    let effective_target = effective_target(tc_cfg);
    let release_dir = match effective_target.as_deref() {
        Some(triple) => shared_target_dir.join(triple).join("release"),
        None => shared_target_dir.join("release"),
    };

    let mut cmd = Command::new("cargo");
    cmd.arg(tc_cfg.plus_arg())
        .arg("rustc")
        .arg("--release")
        .arg("--manifest-path")
        .arg(&manifest_path);
    if let Some(triple) = effective_target.as_deref() {
        cmd.arg("--target").arg(triple);
    }
    cmd.arg("--")
        .arg(format!("--emit=llvm-ir={}", ll_path.display()));
    cmd.current_dir(&poj)
        .env("CARGO_TARGET_DIR", &shared_target_dir)
        .env("CARGO_INCREMENTAL", "0")
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTC")
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .env_remove("CARGO_MAKEFLAGS");

    {
        let _lock = TARGET_CACHE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _target_cleanup = TargetCleanupGuard {
            release_dir: &release_dir,
            unit_prefix: &unit,
        };

        let poj_lock = poj.join("Cargo.lock");
        if lock_cache_path.is_file() {
            let _ = fs::copy(&lock_cache_path, &poj_lock);
        }

        pdebug!(
            TAG,
            "开始编译临时 IR 单元: {} (toolchain={},allocator={})",
            unit,
            tc_cfg.toolchain(),
            alloc_tag
        );

        let output = cmd.output().map_err(|err| {
            let msg = format!("调用 cargo ({}) 失败: {}", tc_cfg.plus_arg(), err);
            pwarn!(TAG, "{}", msg);
            msg
        })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let msg = format!(
                "编译临时 IR 单元 {} 失败 (status={}):\n{}",
                unit, output.status, stderr
            );
            pwarn!(TAG, "{}", msg);
            return Err(msg);
        }

        if !lock_cache_path.exists() && poj_lock.is_file() {
            let tmp_lock = shared_target_dir.join(format!("Cargo.lock.{alloc_tag}.tmp.{unit}"));
            if fs::copy(&poj_lock, &tmp_lock).is_ok() {
                let _ = fs::rename(&tmp_lock, &lock_cache_path);
                let _ = fs::remove_file(&tmp_lock);
            }
        }
        // _target_cleanup 先于 _lock 析构，保证持锁清理产物。
    }

    match fs::read_to_string(&ll_path) {
        Ok(ir) => {
            pdebug!(
                TAG,
                "成功生成 LLVM IR: {} (bytes={})",
                ll_path.display(),
                ir.len()
            );
            Ok(ir)
        }
        Err(err) => {
            let msg = format!("读取生成的 IR 文件 {} 失败: {}", ll_path.display(), err);
            pwarn!(TAG, "{}", msg);
            Err(msg)
        }
    }
}

#[inline]
fn is_unit_artifact(file_name: &str, prefix: &str) -> bool {
    file_name
        .strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-') || rest.starts_with('.'))
}

/// 退出时清理线程私有的临时源码目录。
struct PojCleanupGuard<'a> {
    poj_dir: &'a Path,
}

impl Drop for PojCleanupGuard<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.poj_dir);
    }
}

/// 持锁期间清理 `target_cache` 中当前单元的产物。
struct TargetCleanupGuard<'a> {
    release_dir: &'a Path,
    unit_prefix: &'a str,
}

impl Drop for TargetCleanupGuard<'_> {
    fn drop(&mut self) {
        let lib_prefix = format!("lib{}", self.unit_prefix);
        let subdirs = [
            self.release_dir.to_path_buf(),
            self.release_dir.join("deps"),
            self.release_dir.join("build"),
            self.release_dir.join(".fingerprint"),
        ];

        for dir in subdirs {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && (is_unit_artifact(name, self.unit_prefix)
                        || is_unit_artifact(name, &lib_prefix))
                {
                    if path.is_dir() {
                        let _ = fs::remove_dir_all(path);
                    } else {
                        let _ = fs::remove_file(path);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_unit_artifact() {
        let prefix = "ir_unit_100_1_99";
        assert!(is_unit_artifact("ir_unit_100_1_99", prefix));
        assert!(is_unit_artifact("ir_unit_100_1_99.d", prefix));
        assert!(is_unit_artifact("ir_unit_100_1_99-a1b2c3d4.rlib", prefix));
        assert!(!is_unit_artifact("ir_unit_100_1_990.d", prefix));
        assert!(!is_unit_artifact("ir_unit_100_1_99_extra", prefix));
    }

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
        // println!("{}", ir);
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
    fn test_level_zero_uses_little_endian_obfbytes() {
        let (_, _, lazy) = slice2fn(&[0x12u8, 0x34, 0xff], 0, false);
        assert!(!lazy);
        let (code, _, _) = slice2fn(&[0x1234u16, 0xabcd], 0, true);
        assert!(code.contains("obfstr::obfbytes!(let raw = &[0x34,0x12,0xcd,0xab];);"));
        assert!(code.contains("from_le_bytes"));
        assert!(!code.contains("obfstr2::w0!"));

        let (stack_code, _, _) = slice2fn(&[0x0123_4567_89AB_CDEFu64], 0, false);
        assert!(
            stack_code.contains(
                "obfstr::obfbytes!(let raw = &[0xef,0xcd,0xab,0x89,0x67,0x45,0x23,0x1];);"
            )
        );
        assert!(stack_code.contains("out_buf.add(idx).write(u64::from_le_bytes(bytes));"));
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
    fn test_to_array_literal() {
        assert_eq!(to_array_literal::<u8>(&[]), "[]");
        assert_eq!(to_array_literal(&[0x61u8, 0x62, 0xFF]), "[0x61,0x62,0xff]");
        assert_eq!(to_array_literal(&[0x0041u16, 0x4E2D]), "[0x41,0x4e2d]");
        assert_eq!(to_array_literal(&[0xDEAD_BEEFu32, 1]), "[0xdeadbeef,0x1]");
        assert_eq!(
            to_array_literal(&[0x0123_4567_89AB_CDEFu64]),
            "[0x123456789abcdef]"
        );
        assert_eq!(
            to_array_literal(&[0x0123_4567_89AB_CDEF_0123_4567_89AB_CDEFu128]),
            "[0x123456789abcdef0123456789abcdef]"
        );
    }

    #[test]
    fn test_resolve_sym_multi_to_ir() {
        let (code1, name1) = resolve_sym_multi(&["foo\0", "_foo@12"], 1);
        let ir1 = to_ir(&[code1.as_str()]).expect("多候选解析桩应当成功编译");
        assert!(ir1.contains(&name1), "生成的 IR 缺少解析桩 {name1}");

        let (code0, name0) = resolve_sym_multi(&["\x01bar", "bar"], 0);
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
