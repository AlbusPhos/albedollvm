; tests/passes/affine_encoding/demo_llvm_ir/flags.ll
;
; AffineEncoding 语义标志样本：
; - trunc nuw/nsw 保持原指令并在边界解码操作数；若把原标志保留/作用在编码操作数上会引入 poison；
; - icmp samesign eq/ne 必须保持明文比较（边界解码操作数）；
; - 无标志的 add 仍应正常进入编码域。

target triple = "x86_64-unknown-linux-gnu"

define i32 @trunc_nuw(i64 %x) {
entry:
  %t = trunc nuw i64 %x to i32
  ret i32 %t
}

define i32 @trunc_nsw(i64 %x) {
entry:
  %t = trunc nsw i64 %x to i32
  ret i32 %t
}

define i1 @samesign_eq(i32 %x, i32 %y) {
entry:
  %a = add i32 %x, %y
  %c = icmp samesign eq i32 %a, %y
  ret i1 %c
}

define i1 @samesign_ne(i32 %x, i32 %y) {
entry:
  %a = add i32 %x, %y
  %c = icmp samesign ne i32 %a, %y
  ret i1 %c
}

define i32 @normal_add(i32 %x, i32 %y) {
entry:
  %a = add i32 %x, %y
  ret i32 %a
}
