; tests/passes/affine_encoding/demo_llvm_ir/trunc_invoke_flag.ll
;
; invoke 结果定义在终结符上，无法建立编码；带 nuw 的 trunc 在编码失败时
; 必须保留原标志，不能提前清除。

target triple = "x86_64-unknown-linux-gnu"

declare i32 @callee()
declare i32 @pers(ptr, i32, ptr)

define i16 @trunc_invoke() personality ptr @pers {
entry:
  %inv = invoke i32 @callee() to label %ok unwind label %lpad

ok:
  %t = trunc nuw i32 %inv to i16
  ret i16 %t

lpad:
  %lp = landingpad { ptr, i32 } cleanup
  resume { ptr, i32 } %lp
}
