; tests/passes/instruction_substitute/demo_llvm_ir/edge.ll
;
; InstructionSubstitute 常量操作数安全门控样本：
; - phi_loop: PHI 入边常量下沉到前驱终结符之前；
; - gep_array: 数组索引常量可分裂；
; - gep_struct: 结构体字段索引常量不可分裂；
; - switch_user / alloca_user / intrinsic_user: 对应使用者整条跳过；
; - call_user: 普通调用实参常量可分裂。

target triple = "x86_64-unknown-linux-gnu"

%S = type { i32, i32 }

declare void @use(i32)
declare i32 @tail_callee(i32)
declare i32 @llvm.ctpop.i32(i32)

define i32 @phi_loop(i32 %n) {
entry:
  br label %loop

loop:
  %i = phi i32 [ 0, %entry ], [ %next, %loop ]
  %next = add i32 %i, 1
  %done = icmp eq i32 %next, %n
  br i1 %done, label %exit, label %loop

exit:
  ret i32 %next
}

define i64 @gep_array(ptr %p) {
entry:
  %a = getelementptr [4 x i64], ptr %p, i64 0, i64 2
  %v = load i64, ptr %a
  ret i64 %v
}

define i32 @gep_struct(ptr %s) {
entry:
  %a = getelementptr %S, ptr %s, i64 0, i32 1
  %v = load i32, ptr %a
  ret i32 %v
}

define i32 @switch_user(i32 %x) {
entry:
  switch i32 1, label %default [ i32 2, label %other ]

default:
  ret i32 %x

other:
  ret i32 %x
}

define i32 @alloca_user(i32 %x) {
entry:
  %a = alloca i32, i32 4
  store i32 %x, ptr %a
  %v = load i32, ptr %a
  ret i32 %v
}

define i32 @intrinsic_user(i32 %x) {
entry:
  %v = call i32 @llvm.ctpop.i32(i32 7)
  %r = add i32 %v, %x
  ret i32 %r
}

define void @call_user() {
entry:
  call void @use(i32 42)
  ret void
}

define i32 @musttail_call(i32 %x) {
entry:
  %r = musttail call i32 @tail_callee(i32 5)
  ret i32 %r
}
