; tests/passes/instruction_substitute/demo_llvm_ir/substitute.ll
;
; InstructionSubstitute 最小 IR 样本：
; - arith: 覆盖 add/sub/xor/and/or 与 icmp eq/ne 的二进制/比较替换；
; - const_user: 两个常量操作数应共享函数级噪音对（仅两次 volatile load）；
; - naked_fn: naked 函数必须整函数跳过；
; - sink: 声明函数必须跳过。

target triple = "x86_64-unknown-linux-gnu"

declare i32 @sink(i32)

define i32 @arith(i32 %x, i32 %y) {
entry:
  %a = add i32 %x, %y
  %b = sub i32 %a, %y
  %c = xor i32 %b, %x
  %d = and i32 %c, %y
  %e = or i32 %d, %a
  %f = icmp eq i32 %e, 7
  %g = icmp ne i32 %e, 0
  %h = zext i1 %f to i32
  %i = zext i1 %g to i32
  %j = add i32 %h, %i
  %k = add i32 %j, %e
  ret i32 %k
}

define i64 @const_user(i64 %x) {
entry:
  %a = add i64 %x, 1234
  %b = xor i64 %a, 5678
  ret i64 %b
}

define i32 @naked_fn() naked {
entry:
  %a = add i32 7, 9
  ret i32 %a
}

define i32 @declaration_only_wrapper(i32 %x) {
entry:
  %r = call i32 @sink(i32 %x)
  ret i32 %r
}
