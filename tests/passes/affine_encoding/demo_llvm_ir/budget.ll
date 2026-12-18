; tests/passes/affine_encoding/demo_llvm_ir/budget.ll
;
; AffineEncoding max_replaced_insts 预算样本：
; 函数包含两条非 icmp 的 add 与一条夹在中间的 icmp eq/ne。

target triple = "x86_64-unknown-linux-gnu"

define i32 @budget(i32 %x, i32 %y) {
entry:
  %a = add i32 %x, %y
  %c = icmp eq i32 %a, 1
  %z = zext i1 %c to i32
  %b = add i32 %a, %z
  ret i32 %b
}
