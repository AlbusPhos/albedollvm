; tests/passes/mixed_boolean_arithmetic/demo_llvm_ir/undef.ll
;
; MixedBooleanArithmetic undef/poison 单次冻结样本：
; - scalar_mix: 标量 add 与 icmp 的 undef/poison 操作数各只 freeze 一次；
; - vector_mix: 固定宽度向量 undef/poison 操作数各只 freeze 一次；
; - scalable_mix: 可扩展向量 poison 操作数只 freeze 一次；
; - both_mix: 两个操作数均为 undef 时分别 freeze，共两条 freeze；
; - flagged_mix: add nsw 的 undef 操作数先 freeze，再以无 flag 包裹算术精化。

target triple = "x86_64-unknown-linux-gnu"

define i32 @scalar_mix(i32 %y) {
entry:
  %a = add i32 undef, %y
  %b = icmp eq i32 poison, %y
  %c = zext i1 %b to i32
  %d = add i32 %a, %c
  ret i32 %d
}

define <4 x i32> @vector_mix(<4 x i32> %y) {
entry:
  %a = add <4 x i32> undef, %y
  %b = icmp ne <4 x i32> poison, %y
  %c = zext <4 x i1> %b to <4 x i32>
  %d = add <4 x i32> %a, %c
  ret <4 x i32> %d
}

define <vscale x 4 x i32> @scalable_mix(<vscale x 4 x i32> %y) {
entry:
  %a = add <vscale x 4 x i32> poison, %y
  ret <vscale x 4 x i32> %a
}

define i32 @both_mix() {
entry:
  %r = add i32 undef, undef
  ret i32 %r
}

define i32 @flagged_mix(i32 %y) {
entry:
  %r = add nsw i32 undef, %y
  ret i32 %r
}
