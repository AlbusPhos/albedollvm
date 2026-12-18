; tests/passes/mixed_boolean_arithmetic/demo_llvm_ir/target.ll
;
; MixedBooleanArithmetic target_func 门控样本。

target triple = "x86_64-unknown-linux-gnu"

define i32 @target_fn(i32 %x) {
entry:
  %a = add i32 %x, 11
  ret i32 %a
}

define i32 @excluded_fn(i32 %x) {
entry:
  %a = add i32 %x, 22
  ret i32 %a
}

define i32 @tuned_fn(i32 %x) {
entry:
  %a = add i32 %x, 33
  ret i32 %a
}

define i32 @abstain_fn(i32 %x) {
entry:
  %a = add i32 %x, 44
  ret i32 %a
}
