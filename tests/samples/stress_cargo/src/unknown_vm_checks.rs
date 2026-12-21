// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/samples/stress_cargo/src/unknown_vm_checks.rs

use crate::submit;
use std::hint::black_box;

use anyhow::{Result, ensure};

use crate::unknown_vm::Result as VmResult;
use crate::unknown_vm::ffi::{Symbol, SymbolSource};
use crate::unknown_vm::mem::{Area, Memory, Permission, Segment, make_addr};
use crate::unknown_vm::opcode::{CodeBuf, DecodedInst, Opcode, arg_flag};
use crate::unknown_vm::reg::{self, Registers};
use crate::unknown_vm::vm::{Vm, VmStatus};

fn vm_calc_crc32(input: &[u8]) -> VmResult<u32> {
    let mut raw_code = [0u8; 128];
    let mut cb = CodeBuf::new(&mut raw_code);

    cb.dst_imm32(Opcode::Mov, reg::ud(0), 0xFFFF_FFFF)?;
    cb.dst_imm8(Opcode::Mov, reg::uq(3), 0)?;

    let byte_loop = cb.offset();
    cb.cmp_reg(Opcode::CmpEq, false, reg::uq(3), reg::uq(2))?;
    let br_done = cb.br_rel8_fwd(true)?;

    cb.dst_s1_s2(Opcode::Load, reg::ub(1), reg::uq(1), reg::uq(3))?;
    cb.dst_s1(Opcode::CastU, reg::ud(1), reg::ub(1))?;
    cb.dst_s1_s2(Opcode::Xor, reg::ud(0), reg::ud(0), reg::ud(1))?;

    cb.dst_imm8(Opcode::Mov, reg::ub(2), 8)?;

    let bit_loop = cb.offset();
    cb.dst_s1_imm8(Opcode::And, reg::ud(2), reg::ud(0), 1)?;
    cb.cmp_imm8(Opcode::CmpNe, false, reg::ud(2), 0)?;
    cb.dst_s1_imm8(Opcode::LShr, reg::ud(0), reg::ud(0), 1)?;
    cb.dst_s1_imm32(Opcode::Xor, reg::ud(3), reg::ud(0), 0xEDB8_8320)?;
    cb.dst_s1(Opcode::Select, reg::ud(0), reg::ud(3))?;

    cb.dst_s1_imm8(Opcode::Sub, reg::ub(2), reg::ub(2), 1)?;
    cb.cmp_imm8(Opcode::CmpNe, false, reg::ub(2), 0)?;
    cb.br_rel8_to(true, bit_loop)?;

    cb.dst_s1_imm8(Opcode::Add, reg::uq(3), reg::uq(3), 1)?;
    cb.jmp_rel8_to(byte_loop)?;

    cb.patch_rel8(br_done)?;
    cb.dst_s1(Opcode::Not, reg::ud(0), reg::ud(0))?;
    cb.op0(Opcode::Halt)?;

    let mut stack = [0u8; 128];
    let mem = Memory {
        mem: [
            Segment {
                name: "stack",
                area: Area::SliceMut(&mut stack),
                permission: Permission::RW,
            },
            Segment {
                name: "input",
                area: Area::Slice(input),
                permission: Permission::R,
            },
            Segment {
                name: "code",
                area: Area::Slice(cb.as_slice()),
                permission: Permission::RX,
            },
            Segment {
                name: "ffi",
                area: Area::Slice(&[]),
                permission: Permission::R,
            },
        ],
    };

    let mut vm = Vm::new(mem, 0);
    vm.regs.write_int(reg::uq(1), make_addr(1, 0))?;
    vm.regs.write_int(reg::uq(2), input.len() as u64)?;

    if vm.run()? != VmStatus::Halted {
        return Err("VM 未正常停机");
    }
    Ok(vm.regs.read_int(reg::ud(0))? as u32)
}

fn host_crc32(input: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in input {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

pub async fn test_unknown_vm_crc32_differential() -> Result<()> {
    let payload = black_box(b"123456789".as_slice());
    let crc = vm_calc_crc32(payload).map_err(anyhow::Error::msg)?;
    ensure!(crc == 0xCBF4_3926, "VM CRC32 标准向量错误：{crc:#010x}");

    let empty_crc = vm_calc_crc32(black_box(b"".as_slice())).map_err(anyhow::Error::msg)?;
    ensure!(empty_crc == 0, "VM CRC32 空输入错误：{empty_crc:#010x}");

    let mut data = [0u8; 64];
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for byte in &mut data {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }

    for len in [0usize, 1, 7, 8, 17, 32, 64] {
        let input = black_box(&data[..len]);
        let vm_crc = vm_calc_crc32(input).map_err(anyhow::Error::msg)?;
        let host_crc = black_box(host_crc32(input));
        ensure!(
            vm_crc == host_crc,
            "VM CRC32 与宿主机结果不一致（len={len}）：vm={vm_crc:#010x} host={host_crc:#010x}"
        );
    }

    Ok(())
}
submit!(test_unknown_vm_crc32_differential);

fn host_double_add(regs: &mut Registers, _mem: &mut Memory<'_, 4>) -> VmResult<()> {
    let a = regs.read_int(reg::uq(1))?;
    let b = regs.read_int(reg::uq(2))?;
    regs.write_int(reg::uq(0), (a + b) * 2)?;
    Ok(())
}

fn vm_host_ffi_call() -> VmResult<u64> {
    let mut stack = [0u8; 256];
    let mut data = [0u8; 64];
    let mut code = [0u8; 64];
    let ffi_addr = make_addr(3, 0);

    let mut c = 0;
    code[c..c + 4].copy_from_slice(&[
        Opcode::Mov as u8,
        arg_flag::DST | arg_flag::IMM8,
        reg::uq(1),
        10,
    ]);
    c += 4;
    code[c..c + 4].copy_from_slice(&[
        Opcode::Mov as u8,
        arg_flag::DST | arg_flag::IMM8,
        reg::uq(2),
        20,
    ]);
    c += 4;
    code[c] = Opcode::Call as u8;
    code[c + 1] = arg_flag::IMM64;
    code[c + 2..c + 10].copy_from_slice(&ffi_addr.to_le_bytes());
    c += 10;
    code[c..c + 2].copy_from_slice(&[Opcode::Halt as u8, arg_flag::NONE]);

    let sym = Symbol::new("host_double_add", SymbolSource::Host(host_double_add));
    let ffi_bytes = sym.to_ne_bytes();

    let mem = Memory {
        mem: [
            Segment {
                name: "stack",
                area: Area::SliceMut(&mut stack),
                permission: Permission::RW,
            },
            Segment {
                name: "data",
                area: Area::SliceMut(&mut data),
                permission: Permission::RW,
            },
            Segment {
                name: "code",
                area: Area::Slice(&code),
                permission: Permission::RX,
            },
            Segment {
                name: "ffi",
                area: Area::Slice(&ffi_bytes),
                permission: Permission::R,
            },
        ],
    };

    let mut vm = Vm::new(mem, 0);
    if vm.run()? != VmStatus::Halted {
        return Err("VM 未正常停机");
    }
    vm.regs.read_int(reg::uq(0))
}

pub async fn test_unknown_vm_host_ffi() -> Result<()> {
    let result = vm_host_ffi_call().map_err(anyhow::Error::msg)?;
    ensure!(result == 60, "VM 宿主机 FFI 回调结果错误：{result}");
    Ok(())
}
submit!(test_unknown_vm_host_ffi);

fn vm_symbol_export_call(name: &str, args: &[u64]) -> VmResult<u64> {
    let mut stack = [0u8; 256];
    let mut data = [0u8; 64];
    let mut raw_code = [0u8; 128];
    let mut cb = CodeBuf::new(&mut raw_code);

    let fn_square_offset = cb.offset();
    cb.dst_s1_s2(Opcode::Mul, reg::uq(0), reg::uq(1), reg::uq(1))?;
    cb.op0(Opcode::Ret)?;

    let fn_sum_sq_offset = cb.offset();
    let ffi_square_addr = make_addr(3, 0);

    cb.emit(Opcode::Push, arg_flag::S1, 0, reg::uq(2), 0, 0)?;
    cb.emit(Opcode::Call, arg_flag::IMM64, 0, 0, 0, ffi_square_addr)?;
    cb.emit(Opcode::Pop, arg_flag::DST, reg::uq(1), 0, 0, 0)?;
    cb.emit(Opcode::Push, arg_flag::S1, 0, reg::uq(0), 0, 0)?;
    cb.emit(Opcode::Call, arg_flag::IMM64, 0, 0, 0, ffi_square_addr)?;
    cb.emit(Opcode::Pop, arg_flag::DST, reg::uq(3), 0, 0, 0)?;
    cb.dst_s1_s2(Opcode::Add, reg::uq(0), reg::uq(3), reg::uq(0))?;
    cb.op0(Opcode::Ret)?;

    let sym_square = Symbol::<4>::new(
        "vm_square",
        SymbolSource::Vm(make_addr(2, fn_square_offset)),
    );
    let sym_sum_sq = Symbol::<4>::new(
        "vm_sum_of_squares",
        SymbolSource::Vm(make_addr(2, fn_sum_sq_offset)),
    );

    let mut ffi_table = [0u8; Symbol::<4>::SIZE * 2];
    ffi_table[..Symbol::<4>::SIZE].copy_from_slice(&sym_square.to_ne_bytes());
    ffi_table[Symbol::<4>::SIZE..].copy_from_slice(&sym_sum_sq.to_ne_bytes());

    let mem = Memory {
        mem: [
            Segment {
                name: "stack",
                area: Area::SliceMut(&mut stack),
                permission: Permission::RW,
            },
            Segment {
                name: "data",
                area: Area::SliceMut(&mut data),
                permission: Permission::RW,
            },
            Segment {
                name: "code",
                area: Area::Slice(cb.as_slice()),
                permission: Permission::RX,
            },
            Segment {
                name: "ffi",
                area: Area::Slice(&ffi_table),
                permission: Permission::R,
            },
        ],
    };

    let mut vm = Vm::new(mem, 0);
    vm.call_export(name, args)
}

pub async fn test_unknown_vm_symbol_export() -> Result<()> {
    let square = vm_symbol_export_call("vm_square", &[9]).map_err(anyhow::Error::msg)?;
    ensure!(square == 81, "VM 导出函数 vm_square(9) 结果错误：{square}");

    let sum_sq = vm_symbol_export_call("vm_sum_of_squares", &[3, 4]).map_err(anyhow::Error::msg)?;
    ensure!(
        sum_sq == 25,
        "VM 嵌套调用 vm_sum_of_squares(3, 4) 结果错误：{sum_sq}"
    );

    ensure!(
        vm_symbol_export_call("non_existent_fn", &[]).is_err(),
        "查找不存在的 VM 导出符号应返回错误"
    );
    Ok(())
}
submit!(test_unknown_vm_symbol_export);

fn vm_register_views() -> VmResult<(u64, u64, f64, f64)> {
    let mut raw_code = [0u8; 96];
    let mut cb = CodeBuf::new(&mut raw_code);

    cb.dst_imm64(Opcode::Mov, reg::uq(0), 0x1122_3344_5566_7788)?;
    cb.dst_imm32(Opcode::Mov, reg::uw(1), 0xBEEF)?;
    cb.dst_s1(Opcode::CastU, reg::uq(2), reg::uw(1))?;

    cb.dst_imm32(Opcode::Mov, reg::ff(0), 1.0f32.to_bits())?;
    cb.dst_imm64(Opcode::Mov, reg::fd(1), 2.5f64.to_bits())?;
    cb.dst_s1_s2(Opcode::Add, reg::fd(2), reg::fd(1), reg::fd(1))?;
    cb.dst_s1(Opcode::CastU, reg::fd(3), reg::ff(0))?;
    cb.op0(Opcode::Halt)?;

    let mut stack = [0u8; 16];
    let empty = [0u8; 0];
    let mem = Memory {
        mem: [
            Segment {
                name: "stack",
                area: Area::SliceMut(&mut stack),
                permission: Permission::RW,
            },
            Segment {
                name: "data",
                area: Area::Slice(&empty),
                permission: Permission::R,
            },
            Segment {
                name: "code",
                area: Area::Slice(cb.as_slice()),
                permission: Permission::RX,
            },
            Segment {
                name: "ffi",
                area: Area::Slice(&empty),
                permission: Permission::R,
            },
        ],
    };

    let mut vm = Vm::new(mem, 0);
    if vm.run()? != VmStatus::Halted {
        return Err("VM 未正常停机");
    }
    Ok((
        vm.regs.read_int(reg::uq(0))?,
        vm.regs.read_int(reg::uq(2))?,
        vm.regs.read_f64(reg::fd(2))?,
        vm.regs.read_f64(reg::fd(3))?,
    ))
}

pub async fn test_unknown_vm_register_views() -> Result<()> {
    let (wide, cast_u16, sum, cast_f32) = vm_register_views().map_err(anyhow::Error::msg)?;
    ensure!(
        wide == 0x1122_3344_5566_7788,
        "64 位立即数写入错误：{wide:#018x}"
    );
    ensure!(cast_u16 == 0xBEEF, "u16 视图读取/扩展错误：{cast_u16:#x}");
    ensure!(sum == 5.0, "f64 加法结果错误：{sum}");
    ensure!(cast_f32 == 1.0, "f32→f64 转换结果错误：{cast_f32}");
    ensure!(
        Registers::is_float(reg::ff(0)) && Registers::is_float(reg::fd(1)),
        "浮点寄存器别名应被识别为浮点视图"
    );
    ensure!(
        !Registers::is_float(reg::uq(0)),
        "通用寄存器不应被识别为浮点视图"
    );
    Ok(())
}
submit!(test_unknown_vm_register_views);

pub async fn test_unknown_vm_error_semantics() -> Result<()> {
    ensure!(
        DecodedInst::decode(&[Opcode::Add as u8]).is_err(),
        "截断指令应解码失败"
    );
    ensure!(
        DecodedInst::decode(&[0xFF, arg_flag::NONE]).is_err(),
        "非法 opcode 应解码失败"
    );

    let decoded = DecodedInst::decode(&[
        Opcode::Mov as u8,
        arg_flag::DST | arg_flag::IMM16,
        0,
        0x34,
        0x12,
    ])
    .map_err(anyhow::Error::msg)?;
    ensure!(
        decoded.op == Opcode::Mov
            && decoded.uimm == 0x1234
            && decoded.imm_bytes == 2
            && decoded.len == 5,
        "16 位立即数解码结果错误：{decoded:?}"
    );

    let mut raw_code = [0u8; 32];
    let mut cb = CodeBuf::new(&mut raw_code);
    cb.dst_imm8(Opcode::Mov, reg::ud(0), 1)
        .map_err(anyhow::Error::msg)?;
    cb.dst_s1_s2(Opcode::UDiv, reg::ud(0), reg::ud(0), reg::ud(1))
        .map_err(anyhow::Error::msg)?;
    cb.op0(Opcode::Halt).map_err(anyhow::Error::msg)?;

    let mut stack = [0u8; 64];
    let empty = [0u8; 0];
    let mem = Memory {
        mem: [
            Segment {
                name: "stack",
                area: Area::SliceMut(&mut stack),
                permission: Permission::RW,
            },
            Segment {
                name: "data",
                area: Area::Slice(&empty),
                permission: Permission::R,
            },
            Segment {
                name: "code",
                area: Area::Slice(cb.as_slice()),
                permission: Permission::RX,
            },
            Segment {
                name: "ffi",
                area: Area::Slice(&empty),
                permission: Permission::R,
            },
        ],
    };

    let mut vm = Vm::new(mem, 0);
    match vm.run() {
        Err(err) => ensure!(err.contains("Division by zero"), "除零错误信息异常：{err}"),
        Ok(status) => {
            return Err(anyhow::anyhow!("VM 除零未返回错误，状态：{status:?}"));
        }
    }

    let mut stack = [0u8; 16];
    let ro = [0u8; 16];
    let empty = [0u8; 0];
    let mut mem = Memory {
        mem: [
            Segment {
                name: "stack",
                area: Area::SliceMut(&mut stack),
                permission: Permission::RW,
            },
            Segment {
                name: "ro",
                area: Area::Slice(&ro),
                permission: Permission::R,
            },
            Segment {
                name: "code",
                area: Area::Slice(&empty),
                permission: Permission::RX,
            },
            Segment {
                name: "ffi",
                area: Area::Slice(&empty),
                permission: Permission::R,
            },
        ],
    };

    ensure!(
        mem.read_bytes(make_addr(9, 0), 1).is_err(),
        "访问非法段号应返回错误"
    );
    ensure!(
        mem.write_bytes(make_addr(1, 0), 1).is_err(),
        "写入只读段应返回错误"
    );
    ensure!(mem.mem[1].name == "ro", "内存段名称读取异常");
    ensure!(
        !Permission::NONE.can_read()
            && !Permission::NONE.can_write()
            && !Permission::NONE.can_exec(),
        "Permission::NONE 不应具备任何权限"
    );
    ensure!(
        Permission::RWX.can_read() && Permission::RWX.can_write() && Permission::RWX.can_exec(),
        "Permission::RWX 应具备全部权限"
    );

    let mut owned = Area::Owned(vec![0u8; 4]);
    owned.as_mut_slice().map_err(anyhow::Error::msg)?[0] = 0x5A;
    ensure!(owned.as_slice()[0] == 0x5A, "Area::Owned 读写语义错误");

    Ok(())
}
submit!(test_unknown_vm_error_semantics);
