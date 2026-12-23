;
; tests/passes/affine_encoding/demo_llvm_ir/phi_encode.ll
;
; AffineEncoding PHI 编码样本：每个 PHI 统一密钥，入边在前驱终结符前重编码；
; 循环 PHI 的背边来自已编码指令，需要 rekey 回 PHI 自身的密钥。

target triple = "x86_64-unknown-linux-gnu"

define i32 @loop_phi(i32 %n) {
entry:
  br label %loop

loop:
  %i = phi i32 [ 0, %entry ], [ %next, %loop ]
  %acc = phi i32 [ 1, %entry ], [ %acc2, %loop ]
  %acc2 = add i32 %acc, %i
  %next = add i32 %i, 1
  %done = icmp eq i32 %next, %n
  br i1 %done, label %exit, label %loop

exit:
  %r = phi i32 [ %acc2, %loop ]
  ret i32 %r
}

define i32 @diamond(i32 %x, i1 %c) {
entry:
  br i1 %c, label %t, label %f

t:
  %tv = add i32 %x, 3
  br label %join

f:
  %fv = mul i32 %x, 5
  br label %join

join:
  %j = phi i32 [ %tv, %t ], [ %fv, %f ]
  %out = add i32 %j, 1
  ret i32 %out
}
