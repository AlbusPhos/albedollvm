; tests/passes/anti_disassembly/demo_llvm_ir/anti_aarch64.ll
;
; 非 x86 架构样本：Pass 应直接跳过。

target triple = "aarch64-unknown-linux-gnu"

define i32 @target_fn(i32 %x) {
entry:
  %a = add i32 %x, 1
  ret i32 %a
}
