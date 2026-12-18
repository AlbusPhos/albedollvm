; tests/passes/mixed_boolean_arithmetic/demo_llvm_ir/simd_gated.ll
;
; MixedBooleanArithmetic SIMD 门控样本：
; - refined_vec: 默认 poison refinement 下带 nsw/nuw/disjoint 的向量指令应被无 flag 包裹算术替换；
; - samesign_vec: 带 samesign 的向量比较保持原样；
; - narrow_vec: 元素位宽小于 min_bitwidth 的向量保持原样；
; - non_eq_vec: 非 eq/ne 的向量比较保持原样；
; - float_vec: 浮点向量不参与；
; - scalar_ctrl: 同模块标量指令仍应被替换。

target triple = "x86_64-unknown-linux-gnu"

define <4 x i32> @refined_vec(<4 x i32> %x, <4 x i32> %y) {
entry:
  %a = add nsw <4 x i32> %x, %y
  %b = sub nuw <4 x i32> %a, %y
  %c = or disjoint <4 x i32> %b, %x
  ret <4 x i32> %c
}

define <4 x i32> @samesign_vec(<4 x i32> %x, <4 x i32> %y) {
entry:
  %c = icmp samesign eq <4 x i32> %x, %y
  %z = zext <4 x i1> %c to <4 x i32>
  ret <4 x i32> %z
}

define <4 x i8> @narrow_vec(<4 x i8> %x, <4 x i8> %y) {
entry:
  %a = add <4 x i8> %x, %y
  ret <4 x i8> %a
}

define <4 x i32> @non_eq_vec(<4 x i32> %x, <4 x i32> %y) {
entry:
  %a = icmp ult <4 x i32> %x, %y
  %b = zext <4 x i1> %a to <4 x i32>
  ret <4 x i32> %b
}

define <2 x float> @float_vec(<2 x float> %x, <2 x float> %y) {
entry:
  %a = fadd <2 x float> %x, %y
  %b = fcmp oeq <2 x float> %a, %y
  %s = select <2 x i1> %b, <2 x float> %a, <2 x float> %y
  ret <2 x float> %s
}

define i32 @scalar_ctrl(i32 %x, i32 %y) {
entry:
  %a = add i32 %x, %y
  ret i32 %a
}
