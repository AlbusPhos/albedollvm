; tests/passes/mixed_boolean_arithmetic/demo_llvm_ir/flags.ll
;
; MixedBooleanArithmetic 语义标志样本：
; - poison_refinement_enabled = true（默认）时，nsw/nuw add/sub 与 disjoint or
;   被替换为无 flag 的包裹算术等价表达式；
; - icmp samesign 仍保持原样；
; - 不带这些标志的普通 add/xor/icmp 正常参与替换。

target triple = "x86_64-unknown-linux-gnu"

define i32 @flags_fn(i32 %x, i32 %y) {
entry:
  %a = add nsw i32 %x, %y
  %b = add nuw i32 %x, %y
  %c = sub nsw i32 %a, %b
  %d = sub nuw i32 %c, %x
  %e = or disjoint i32 %d, %y
  %f = icmp samesign eq i32 %e, %x
  %g = icmp samesign ne i32 %e, %y
  %h = add i32 %e, %x
  %i = xor i32 %h, %y
  %j = icmp ne i32 %i, 0
  %k = zext i1 %f to i32
  %l = zext i1 %g to i32
  %m = zext i1 %j to i32
  %n = add i32 %k, %l
  %o = add i32 %n, %m
  %p = add i32 %o, %i
  ret i32 %p
}
