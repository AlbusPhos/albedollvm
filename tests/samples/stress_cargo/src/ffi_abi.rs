// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::submit;
use anyhow::{Result, ensure};
use rand::random;
use std::any::Any;
use std::ffi::c_void;
use std::hint::black_box;

#[cfg(any(unix, windows))]
unsafe extern "C" {
    fn qsort(
        base: *mut c_void,
        num: usize,
        size: usize,
        compar: unsafe extern "C" fn(*const c_void, *const c_void) -> i32,
    );
}

#[cfg(any(unix, windows))]
unsafe extern "C" fn cmp_u64(a: *const c_void, b: *const c_void) -> i32 {
    let va = unsafe { *(a as *const u64) };
    let vb = unsafe { *(b as *const u64) };
    va.cmp(&vb) as i32
}

#[cfg(any(unix, windows))]
pub async fn test_libc_qsort_callback() -> Result<()> {
    let mut data: Vec<u64> = (0..256).map(|_| random::<u64>()).collect();
    let mut expected = data.clone();
    expected.sort_unstable();

    unsafe {
        qsort(
            data.as_mut_ptr() as *mut c_void,
            data.len(),
            std::mem::size_of::<u64>(),
            cmp_u64,
        );
    }

    ensure!(data == expected, "libc qsort callback corrupted sorting");
    Ok(())
}
#[cfg(any(unix, windows))]
submit!(test_libc_qsort_callback);

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn MulDiv(n_number: i32, n_numerator: i32, n_denominator: i32) -> i32;
}

#[cfg(windows)]
pub async fn test_windows_system_abi() -> Result<()> {
    // 验证 Windows x64 Shadow Space (32B) / x86 stdcall 栈清理未被 OLLVM 破坏
    let res = unsafe { MulDiv(std::hint::black_box(1_000_000), 3, 4) };
    ensure!(res == 750_000, "Windows system ABI MulDiv failed: {res}");
    Ok(())
}
#[cfg(windows)]
submit!(test_windows_system_abi);

#[cfg(unix)]
unsafe extern "C" {
    fn memcmp(cx: *const c_void, ct: *const c_void, n: usize) -> i32;
}

#[cfg(unix)]
pub async fn test_unix_posix_abi() -> Result<()> {
    // black_box 阻止 LLVM 在常量数组上把 memcmp 折叠成 `a != b`（丢失符号位）；
    // LLVM 22 的 stub_mem_builtins 构建曾因此把 `memcmp < 0` 误优化为 `setne`。
    let a = std::hint::black_box([0x11_u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
    let mut b = std::hint::black_box(a);
    let eq = unsafe {
        memcmp(
            std::hint::black_box(a.as_ptr().cast()),
            std::hint::black_box(b.as_ptr().cast()),
            std::hint::black_box(a.len()),
        )
    };
    ensure!(eq == 0, "Unix memcmp expected 0, got {eq}");

    b[7] = 0x99;
    let neq = std::hint::black_box(unsafe {
        memcmp(
            std::hint::black_box(a.as_ptr().cast()),
            std::hint::black_box(b.as_ptr().cast()),
            std::hint::black_box(a.len()),
        )
    });
    ensure!(neq < 0, "Unix memcmp expected < 0, got {neq}");
    Ok(())
}
#[cfg(unix)]
submit!(test_unix_posix_abi);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LargeCAbiStruct {
    w0: u64,
    w1: u64,
    w2: u64,
    w3: u64,
}

extern "C" fn transform_large_struct(mut s: LargeCAbiStruct, key: u64) -> LargeCAbiStruct {
    s.w0 = s.w0.wrapping_add(key).rotate_left(17);
    s.w1 ^= s.w0;
    s.w2 = s.w2.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    s.w3 = s.w3.wrapping_sub(s.w2 ^ key);
    s
}

pub async fn test_large_struct_c_abi() -> Result<()> {
    let func: extern "C" fn(LargeCAbiStruct, u64) -> LargeCAbiStruct =
        std::hint::black_box(transform_large_struct);

    let input = LargeCAbiStruct {
        w0: 0x1111_2222_3333_4444,
        w1: 0x5555_6666_7777_8888,
        w2: 0x9999_AAAA_BBBB_CCCC,
        w3: 0xDDDD_EEEE_FFFF_0000,
    };
    let out = func(input, 0xCAFE_BABE_DEAD_BEEF);

    let exp0 = input.w0.wrapping_add(0xCAFE_BABE_DEAD_BEEF).rotate_left(17);
    let exp1 = input.w1 ^ exp0;
    let exp2 = input.w2.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let exp3 = input.w3.wrapping_sub(exp2 ^ 0xCAFE_BABE_DEAD_BEEF);

    ensure!(
        out == LargeCAbiStruct {
            w0: exp0,
            w1: exp1,
            w2: exp2,
            w3: exp3
        },
        "C ABI large struct return (sret) corrupted"
    );
    Ok(())
}
submit!(test_large_struct_c_abi);

trait StreamCipher: Send + Sync {
    fn step(&self, x: u64) -> u64;
    fn as_any(&self) -> &dyn Any;
}

struct XorShiftCipher(u64);
impl StreamCipher for XorShiftCipher {
    fn step(&self, mut x: u64) -> u64 {
        x ^= self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub async fn test_trait_object_vtable() -> Result<()> {
    let cipher: Box<dyn StreamCipher> = Box::new(XorShiftCipher(0x0123_4567_89AB_CDEF));
    ensure!(
        cipher.as_any().is::<XorShiftCipher>(),
        "Vtable TypeId lookup failed"
    );

    let v = cipher.step(0xFEDC_BA98_7654_3210);
    let mut expected = 0xFEDC_BA98_7654_3210_u64 ^ 0x0123_4567_89AB_CDEF;
    expected ^= expected << 13;
    expected ^= expected >> 7;
    expected ^= expected << 17;

    ensure!(v == expected, "Vtable dynamic dispatch result mismatch");
    Ok(())
}
submit!(test_trait_object_vtable);

#[cxx::bridge]
mod cxx_ffi {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct SharedPacket {
        tag: u64,
        payload_a: u64,
        payload_b: u64,
    }

    extern "Rust" {
        fn rust_mix_step(val: u64, index: u64) -> u64;
    }

    unsafe extern "C++" {
        include!("stress_cargo/src/cxx_bridge.hpp");

        type CxxCipherEngine;

        fn new_cipher_engine(seed: u64) -> UniquePtr<CxxCipherEngine>;
        fn process(self: &CxxCipherEngine, data: &[u8]) -> u64;
        fn round_count(self: &CxxCipherEngine) -> u64;

        fn cxx_transform_packet(pkt: SharedPacket, salt: u64) -> SharedPacket;
        fn cxx_invoke_rust_callback(items: &[u64]) -> u64;
        fn cxx_may_throw(should_throw: bool, val: u64) -> Result<u64>;
    }
}

fn rust_mix_step(val: u64, index: u64) -> u64 {
    val.wrapping_add(index.wrapping_mul(0x517c_c1b7_2722_0a95))
        .rotate_left(((index & 31) + 1) as u32)
}

pub async fn test_cxx_opaque_and_shared_struct() -> Result<()> {
    let engine = cxx_ffi::new_cipher_engine(0xcbf2_9ce4_8422_2325);
    ensure!(!engine.is_null(), "UniquePtr<CxxCipherEngine> is null");

    let sample = b"cxx-ollvm-abi-boundary-probe";
    let digest = engine.process(sample);
    ensure!(engine.round_count() == 1);

    let mut expected_acc = 0xcbf2_9ce4_8422_2325_u64;
    for &b in sample {
        expected_acc = (expected_acc ^ (b as u64)).wrapping_mul(0x0100_0000_01b3);
        expected_acc = expected_acc.rotate_left(13);
    }
    ensure!(
        digest == expected_acc,
        "CxxCipherEngine digest mismatch: {digest:#x} != {expected_acc:#x}"
    );

    // 2. 测试共享结构体跨语言传值布局
    let pkt = cxx_ffi::SharedPacket {
        tag: 0x1111_2222_3333_4444,
        payload_a: 0x5555_6666_7777_8888,
        payload_b: 0x9999_AAAA_BBBB_CCCC,
    };
    let salt = 0xDEAD_BEEF_CAFE_BABE;
    let out = cxx_ffi::cxx_transform_packet(pkt, salt);

    let exp_tag = pkt.tag ^ salt;
    let exp_a = pkt.payload_a.wrapping_add(salt) ^ (exp_tag >> 7);
    let exp_b = pkt
        .payload_b
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(exp_a);
    ensure!(
        out == cxx_ffi::SharedPacket {
            tag: exp_tag,
            payload_a: exp_a,
            payload_b: exp_b,
        },
        "CXX SharedPacket layout mismatch"
    );

    Ok(())
}
submit!(test_cxx_opaque_and_shared_struct);

pub async fn test_cxx_callback_and_exception_boundary() -> Result<()> {
    let items = black_box([10_u64, 20, 30, 40, 50, 60, 70, 80]);
    let cxx_res = cxx_ffi::cxx_invoke_rust_callback(&items);
    let rust_ref = items
        .iter()
        .enumerate()
        .fold(black_box(0_u64), |acc, (i, &v)| {
            acc ^ rust_mix_step(v, i as u64)
        });
    ensure!(
        cxx_res == rust_ref,
        "CXX -> Rust callback mismatch: {cxx_res:#x} != {rust_ref:#x}"
    );

    let ok_val = cxx_ffi::cxx_may_throw(false, 0x1234_5678_9ABC_DEF0)?;
    ensure!(ok_val == (0x1234_5678_9ABC_DEF0 ^ 0xA5A5_A5A5_A5A5_A5A5));

    let err = cxx_ffi::cxx_may_throw(true, 0).unwrap_err();
    ensure!(
        err.what().contains("intentional_cxx_exception_probe"),
        "Unexpected C++ exception message: {}",
        err.what()
    );

    Ok(())
}
submit!(test_cxx_callback_and_exception_boundary);
