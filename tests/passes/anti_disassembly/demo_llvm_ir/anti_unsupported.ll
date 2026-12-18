; tests/passes/anti_disassembly/demo_llvm_ir/anti_unsupported.ll
;
; 非支持架构样本（RISC-V）：Pass 应直接跳过。

target triple = "riscv64-unknown-linux-gnu"

define i32 @target_fn(i32 %x) {
entry:
  %a = add i32 %x, 1
  ret i32 %a
}
