; tests/passes/affine_encoding/demo_llvm_ir/affine.ll
;
; AffineEncoding 最小 IR 样本：
; - arith: 覆盖 add/sub/mul const/mul var/neg/not/shl/icmp eq-ne/select；
; - trunc_flow: 编码域 trunc 与后续算术/比较；
; - boundary: and/or/xor/lshr/icmp ult 边界解码；
; - phi_loop: PHI 保持明文并由入边解码；
; - gated_ops: i4 加法应被编码，向量与非 eq/ne 比较保持原样；
; - naked_fn: naked 函数整函数跳过；
; - decl_wrapper: 声明函数不编码。

target triple = "x86_64-unknown-linux-gnu"

declare i32 @sink(i32)

define i32 @arith(i32 %x, i32 %y) {
entry:
  %a = add i32 %x, %y
  %b = sub i32 %a, %y
  %c = mul i32 %b, 5
  %d = mul i32 %c, %a
  %e = sub i32 0, %d
  %f = xor i32 %e, -1
  %g = shl i32 %f, 3
  %h = icmp eq i32 %g, 42
  %i = icmp ne i32 %g, 7
  %j = zext i1 %h to i32
  %k = zext i1 %i to i32
  %l = select i1 %h, i32 %j, i32 %k
  %m = add i32 %l, %g
  ret i32 %m
}

define i32 @trunc_flow(i64 %x) {
entry:
  %t = trunc i64 %x to i32
  %a = add i32 %t, 3
  %u = icmp eq i32 %a, 99
  %z = zext i1 %u to i32
  %r = add i32 %z, %a
  ret i32 %r
}

define i32 @boundary(i32 %x, i32 %y) {
entry:
  %a = add i32 %x, %y
  %b = and i32 %a, %y
  %c = or i32 %b, %x
  %d = xor i32 %c, 85
  %e = lshr i32 %d, 2
  %f = add i32 %e, %a
  %g = icmp ult i32 %f, %y
  %h = zext i1 %g to i32
  %i = add i32 %h, %f
  ret i32 %i
}

define i32 @phi_loop(i32 %n) {
entry:
  br label %loop
loop:
  %i = phi i32 [ 0, %entry ], [ %next, %loop ]
  %acc = phi i32 [ 1, %entry ], [ %acc2, %loop ]
  %mask = and i32 %acc, 255
  %acc2 = add i32 %mask, %i
  %next = add i32 %i, 1
  %done = icmp eq i32 %next, %n
  br i1 %done, label %exit, label %loop
exit:
  %res = add i32 %acc2, %n
  ret i32 %res
}

define i32 @gated_ops(i4 %a, i4 %b, i32 %x, i32 %y) {
entry:
  %narrow = add i4 %a, %b
  %wide = zext i4 %narrow to i32
  %vadd = add <2 x i32> <i32 1, i32 2>, <i32 3, i32 4>
  %lane = extractelement <2 x i32> %vadd, i32 0
  %ult = icmp ult i32 %x, %y
  %cond = select i1 %ult, i32 %wide, i32 %lane
  ret i32 %cond
}

define i32 @naked_fn() naked {
entry:
  %a = add i32 7, 9
  ret i32 %a
}

define i32 @decl_wrapper(i32 %x) {
entry:
  %r = call i32 @sink(i32 %x)
  ret i32 %r
}
