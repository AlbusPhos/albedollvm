// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/samples/stress_cargo/src/unknown_vm/ffi.rs

use super::Result;
use super::mem::Memory;
use super::reg::Registers;

pub type VmHostFn<const N: usize = 4> = fn(&mut Registers, &mut Memory<'_, N>) -> Result<()>;

#[repr(C)]
#[derive(Clone, Copy)]
pub enum SymbolSource<const N: usize = 4> {
    /// 虚拟机内部字节码函数：存储指向第 N-1 段（代码段）的虚拟地址
    Vm(u64),
    /// 宿主机 C/Rust 函数：存储统一包装后的函数入口
    Host(VmHostFn<N>),
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Symbol<const N: usize = 4> {
    pub name: [u8; 32],
    pub source: SymbolSource<N>,
}

impl<const N: usize> Symbol<N> {
    pub const SIZE: usize = size_of::<Self>();

    /// 便捷构造函数：自动将字符串名称填入 32 字节定长数组（多余截断，不足补 0）
    pub fn new(name: &str, source: SymbolSource<N>) -> Self {
        let mut buf = [0u8; 32];
        let bytes = name.as_bytes();
        let len = bytes.len().min(32);
        buf[..len].copy_from_slice(&bytes[..len]);
        Self { name: buf, source }
    }

    /// 读取符号名称字符串（去除末尾填充的 '\0'）
    #[inline]
    pub fn name_str(&self) -> &str {
        let len = self
            .name
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.name.len());
        core::str::from_utf8(&self.name[..len]).unwrap_or("")
    }

    /// 在 FFI 段字节流中按名称查找符号，返回 (符号在段内的字节偏移, Symbol)
    pub fn find_in_bytes(ffi_bytes: &[u8], target_name: &str) -> Result<(usize, Self)> {
        for (idx, chunk) in ffi_bytes.chunks_exact(Self::SIZE).enumerate() {
            let sym = Self::from_bytes(chunk)?;
            if sym.name_str() == target_name {
                return Ok((idx * Self::SIZE, sym));
            }
        }
        Err("FFI symbol not found")
    }

    #[inline(always)]
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < Self::SIZE {
            return Err("FFI symbol slice out of bounds");
        }
        // 安全前提：已确认 `bytes` 至少包含 `Self::SIZE` 字节，允许非对齐读取；字节由宿主
        // 按 `Symbol` 布局写入，返回按位拷贝值且不保留对切片的引用。
        Ok(unsafe { core::ptr::read_unaligned(bytes.as_ptr() as *const Self) })
    }
}

impl Symbol<4> {
    #[inline(always)]
    pub fn to_ne_bytes(self) -> [u8; Self::SIZE] {
        // 安全前提：`Self` 固定为 `Symbol<4>`，返回数组与 `Self` 等长；`Symbol` 为
        // `#[repr(C)]` 的纯位拷贝类型，此处只读取自身有效值，不涉及借用或所有权转移。
        unsafe { core::mem::transmute_copy(&self) }
    }
}
