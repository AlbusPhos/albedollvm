source_filename = "deopt_gate.ll"

declare i32 @llvm.experimental.deoptimize.i32(...)

define i32 @with_deopt(i1 %c) {
entry:
  br i1 %c, label %a, label %b
a:
  %v = call i32 (...) @llvm.experimental.deoptimize.i32() [ "deopt"(i32 1) ]
  ret i32 %v
b:
  ret i32 0
}
