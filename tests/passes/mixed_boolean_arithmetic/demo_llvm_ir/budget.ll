; tests/passes/mixed_boolean_arithmetic/demo_llvm_ir/budget.ll
;
; MixedBooleanArithmetic max_replaced_insts 预算样本：函数包含三条候选指令。

target triple = "x86_64-unknown-linux-gnu"

define i32 @budget(i32 %x, i32 %y) {
entry:
  %a = add i32 %x, %y
  %b = xor i32 %a, %y
  %c = sub i32 %b, %x
  ret i32 %c
}
