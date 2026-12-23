; tests/passes/mixed_boolean_arithmetic/demo_llvm_ir/substitute.ll
;
; MixedBooleanArithmetic 纯 MBA 最小 IR 样本：
; - arith: 覆盖 add/sub/xor/and/or 与 icmp eq/ne 的 MBA 替换；
; - const_user: 常量操作数正常参与 MBA 替换，不新增全局量、仅生成 mba.* 中间指令；
; - gated_ops: i4 加法应被替换，非 eq/ne 比较保持原样；向量见 simd.ll；
; - naked_fn: naked 函数必须整函数跳过；
; - declaration_only_wrapper: 声明函数必须跳过。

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

define i32 @gated_ops(i4 %a, i4 %b, i32 %x, i32 %y) {
entry:
  %narrow = add i4 %a, %b
  %wide = zext i4 %narrow to i32
  %lt = icmp ult i32 %x, %y
  %cond = select i1 %lt, i32 %wide, i32 %y
  ret i32 %cond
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
