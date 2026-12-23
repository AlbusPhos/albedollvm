;
; tests/passes/affine_encoding/demo_llvm_ir/eh_boundary.ll
;
; AffineEncoding 块级门控样本：
; - eh_invoke: invoke/landingpad/resume 函数改为按块处理，普通块照常编码，
;   landingpad 前不得插入任何指令；
; - musttail_fn: musttail 调用后紧邻 ret，块内不建立编码域；
; - bundle_call: 含 operand bundle 的块只做边界解码，其它块照常编码。

target triple = "x86_64-unknown-linux-gnu"

declare i32 @sink(i32)
declare i32 @__gxx_personality_v0(...)

define i32 @eh_invoke(i32 %x) personality ptr @__gxx_personality_v0 {
entry:
  %a = add i32 %x, 7
  %b = mul i32 %a, 3
  invoke i32 @sink(i32 %b) to label %ok unwind label %lp

ok:
  %c = add i32 %b, 1
  ret i32 %c

lp:
  %p = phi i32 [ %b, %entry ]
  %l = landingpad { ptr, i32 }
          cleanup
  %q = add i32 %p, 1
  resume { ptr, i32 } %l
}

define i32 @musttail_fn(i32 %x) {
entry:
  %a = add i32 %x, 5
  %b = mul i32 %a, 3
  %r = musttail call i32 @sink(i32 %b)
  ret i32 %r
}

define i32 @bundle_call(i32 %x) {
entry:
  %a = add i32 %x, 9
  br label %body

body:
  %b = mul i32 %a, 2
  %c = call i32 @sink(i32 %b) [ "unknown_bundle"(i32 %a) ]
  %d = add i32 %c, 1
  ret i32 %d
}
