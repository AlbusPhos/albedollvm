// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/stubs/cff.rs

//! 控制流平坦化 PRNG helper 桩：在宿主模块外推进 `lib-unknown-rand` 生成器状态。
//!
//! 每个编码器族生成 `init`/`peek`/`consume` 三个 C ABI helper，目标函数入口在栈上
//! 分配 256B/align16 的不透明状态槽，后续通过指针调用 helper；状态随调用生命周期
//! 存在，避免全局共享状态在递归/并发/异步场景下破坏编码与解码配对。

use std::sync::LazyLock;

/// PRNG-CFF 使用的 `lib-unknown-rand` 生成器族。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CffRngFamily {
    /// `SplitMix64`：64 位状态，最轻量，恒可用。
    SplitMix64,
    /// `Xoshiro256PlusPlus`：256 位状态，对应旧 Xorshift 编码器。
    Xoshiro,
    /// `Cwg64`：非线性 Weyl 步进，对应旧 PCG32 编码器（保留块数门槛）。
    Cwg,
}

/// 某个生成器族对应的导出符号（init/peek/consume）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CffHelperSymbols {
    pub(crate) init: &'static str,
    pub(crate) peek: &'static str,
    pub(crate) consume: &'static str,
}

impl CffRngFamily {
    pub(crate) const ALL: [Self; 3] = [Self::SplitMix64, Self::Xoshiro, Self::Cwg];

    /// 日志与配置展示名。
    pub(crate) const fn display_name(self) -> &'static str {
        match self {
            Self::SplitMix64 => "SplitMix64",
            Self::Xoshiro => "Xoshiro256PlusPlus",
            Self::Cwg => "Cwg64",
        }
    }

    /// 该族 helper 的导出符号。
    pub(crate) const fn symbols(self) -> CffHelperSymbols {
        match self {
            Self::SplitMix64 => CffHelperSymbols {
                init: "_llvm_cff_splitmix64_init",
                peek: "_llvm_cff_splitmix64_peek",
                consume: "_llvm_cff_splitmix64_consume",
            },
            Self::Xoshiro => CffHelperSymbols {
                init: "_llvm_cff_xoshiro_init",
                peek: "_llvm_cff_xoshiro_peek",
                consume: "_llvm_cff_xoshiro_consume",
            },
            Self::Cwg => CffHelperSymbols {
                init: "_llvm_cff_cwg_init",
                peek: "_llvm_cff_cwg_peek",
                consume: "_llvm_cff_cwg_consume",
            },
        }
    }

    /// 该族生成器的 `lib-unknown-rand` 依赖（仅启用所需特性）。
    const fn extra_dep(self) -> &'static str {
        match self {
            Self::SplitMix64 => {
                r#"lib-unknown-rand = { version = "0.8.1", default-features = false, features = ["rand-splitmix64"] }"#
            }
            Self::Xoshiro => {
                r#"lib-unknown-rand = { version = "0.8.1", default-features = false, features = ["rand-xoshiro"] }"#
            }
            Self::Cwg => {
                r#"lib-unknown-rand = { version = "0.8.1", default-features = false, features = ["rand-cwg"] }"#
            }
        }
    }
}

/// 生成器族对应的固定桩源码。
fn render_helper_source(family: CffRngFamily) -> String {
    let symbols = family.symbols();
    let (module, ty, init_body) = match family {
        CffRngFamily::SplitMix64 => (
            "splitmix64",
            "SplitMix64",
            r#"let _ = hi;
    let s = CffState {
        rng: __TYPE__::from_seed(lo),
        pending: None,
    };
    unsafe { core::ptr::write(state.cast::<State>(), s) };"#,
        ),
        CffRngFamily::Xoshiro => (
            "xoshiro",
            "Xoshiro256PlusPlus",
            r#"let seed = (lo as u128) | ((hi as u128) << 64);
    let s = CffState {
        rng: __TYPE__::from_seed(seed),
        pending: None,
    };
    unsafe { core::ptr::write(state.cast::<State>(), s) };"#,
        ),
        CffRngFamily::Cwg => (
            "cwg",
            "Cwg64",
            r#"let seed = (lo as u128) | ((hi as u128) << 64);
    let s = CffState {
        rng: __TYPE__::from_seed(seed),
        pending: None,
    };
    unsafe { core::ptr::write(state.cast::<State>(), s) };"#,
        ),
    };

    let template = r#"
use lib_unknown_rand::rngs::__MODULE__::__TYPE__;

struct CffState<P> {
    rng: P,
    pending: Option<u32>,
}
type State = CffState<__TYPE__>;

const _: () = {
    assert!(core::mem::size_of::<State>() <= 256);
    assert!(core::mem::align_of::<State>() <= 16);
};

#[inline(never)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __INIT__(state: *mut u8, lo: u64, hi: u64) {
    __INIT_BODY__
}

#[inline(never)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __PEEK__(state: *mut u8) -> u32 {
    let s = unsafe { &mut *state.cast::<State>() };
    match s.pending {
        Some(k) => k,
        None => {
            let k = s.rng.next() as u32;
            s.pending = Some(k);
            k
        }
    }
}

#[inline(never)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __CONSUME__(state: *mut u8) -> u32 {
    let s = unsafe { &mut *state.cast::<State>() };
    let k = match s.pending {
        Some(k) => k,
        None => {
            let k = s.rng.next() as u32;
            s.pending = Some(k);
            k
        }
    };
    s.pending = None;
    k
}
"#;
    template
        .replace("__INIT_BODY__", init_body)
        .replace("__MODULE__", module)
        .replace("__TYPE__", ty)
        .replace("__INIT__", symbols.init)
        .replace("__PEEK__", symbols.peek)
        .replace("__CONSUME__", symbols.consume)
}

fn compile_family(family: CffRngFamily) -> Result<String, String> {
    let code = render_helper_source(family);
    super::super::rs2ir::compile_ir_unit(&[code], family.extra_dep())
}

static SPLITMIX_IR: LazyLock<Result<String, String>> =
    LazyLock::new(|| compile_family(CffRngFamily::SplitMix64));
static XOSHIRO_IR: LazyLock<Result<String, String>> =
    LazyLock::new(|| compile_family(CffRngFamily::Xoshiro));
static CWG_IR: LazyLock<Result<String, String>> =
    LazyLock::new(|| compile_family(CffRngFamily::Cwg));

/// 获取某生成器族 helper 的 LLVM IR（进程内缓存）。
pub(crate) fn cff_helper_ir(family: CffRngFamily) -> Result<String, String> {
    match family {
        CffRngFamily::SplitMix64 => SPLITMIX_IR.clone(),
        CffRngFamily::Xoshiro => XOSHIRO_IR.clone(),
        CffRngFamily::Cwg => CWG_IR.clone(),
    }
}
