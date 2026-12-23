;
; tests/passes/affine_encoding/demo_llvm_ir/vector.ll
;
; AffineEncoding 定长整数向量样本：同一仿射密钥逐 lane 作用，
; 覆盖 splat 常量、向量 icmp eq、select、trunc 与边界 sext。

target triple = "x86_64-unknown-linux-gnu"

define <4 x i32> @vec(<4 x i32> %x, <4 x i32> %y) {
entry:
  %a = add <4 x i32> %x, %y
  %b = mul <4 x i32> %a, <i32 3, i32 3, i32 3, i32 3>
  %c = icmp eq <4 x i32> %b, %a
  %d = select <4 x i1> %c, <4 x i32> %b, <4 x i32> %a
  %e = trunc <4 x i32> %d to <4 x i8>
  %f = sext <4 x i8> %e to <4 x i32>
  %g = add <4 x i32> %f, %d
  ret <4 x i32> %g
}

define <2 x i64> @vec_splat(<2 x i64> %x) {
entry:
  %a = add <2 x i64> %x, <i64 7, i64 7>
  %b = xor <2 x i64> %a, <i64 -1, i64 -1>
  %c = add <2 x i64> %b, %a
  ret <2 x i64> %c
}
