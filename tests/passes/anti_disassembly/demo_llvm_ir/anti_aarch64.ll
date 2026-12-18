; tests/passes/anti_disassembly/demo_llvm_ir/anti_aarch64.ll
;
; AArch64 目标样本：Pass 应按 aarch64 架构生成模板并注入入口。

target triple = "aarch64-unknown-linux-gnu"

define i32 @target_fn(i32 %x) {
entry:
  %a = add i32 %x, 1
  ret i32 %a
}
