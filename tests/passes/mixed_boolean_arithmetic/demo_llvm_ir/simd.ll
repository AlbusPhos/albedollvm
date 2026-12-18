; tests/passes/mixed_boolean_arithmetic/demo_llvm_ir/simd.ll
;
; MixedBooleanArithmetic SIMD 样本：
; - simd_ops: 固定宽度 <4 x i32> 的 add/sub/xor/and/or 与 icmp eq/ne 应被替换；
; - simd_const: 向量常量操作数应正常参与；
; - scalable_ops: 可扩展向量 <vscale x 4 x i32> 应被替换；
; - scalar_mixed: 同一模块中的标量函数继续被替换，用于验证 simd_enabled = false。

target triple = "x86_64-unknown-linux-gnu"

define <4 x i32> @simd_ops(<4 x i32> %x, <4 x i32> %y) {
entry:
  %a = add <4 x i32> %x, %y
  %b = sub <4 x i32> %a, %y
  %c = xor <4 x i32> %b, %x
  %d = and <4 x i32> %c, %y
  %e = or <4 x i32> %d, %a
  %mask = icmp eq <4 x i32> %e, zeroinitializer
  %mask2 = icmp ne <4 x i32> %e, zeroinitializer
  %z = zext <4 x i1> %mask to <4 x i32>
  %z2 = zext <4 x i1> %mask2 to <4 x i32>
  %sum = add <4 x i32> %z, %z2
  %res = add <4 x i32> %sum, %e
  ret <4 x i32> %res
}

define i64 @simd_const(<2 x i64> %x) {
entry:
  %a = add <2 x i64> %x, <i64 1234, i64 5678>
  %b = xor <2 x i64> %a, <i64 1, i64 2>
  %l = extractelement <2 x i64> %b, i32 0
  ret i64 %l
}

define <vscale x 4 x i32> @scalable_ops(<vscale x 4 x i32> %x, <vscale x 4 x i32> %y) {
entry:
  %a = add <vscale x 4 x i32> %x, %y
  %b = xor <vscale x 4 x i32> %a, %y
  %c = icmp ne <vscale x 4 x i32> %b, zeroinitializer
  ret <vscale x 4 x i32> %b
}

define i32 @scalar_mixed(i32 %x, i32 %y) {
entry:
  %a = add i32 %x, %y
  ret i32 %a
}
