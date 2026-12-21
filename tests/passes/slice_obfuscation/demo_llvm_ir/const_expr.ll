source_filename = "const_expr.ll"

@secret = internal constant [25 x i8] c"sk-live-0123456789abcdef\00", align 1

declare void @consume(ptr)

define void @use_call() {
entry:
  call void @consume(ptr getelementptr inbounds ([25 x i8], ptr @secret, i64 0, i64 1))
  ret void
}

define i8 @use_phi(i1 %c) {
entry:
  br i1 %c, label %a, label %b
a:
  br label %merge
b:
  br label %merge
merge:
  %p = phi ptr [ getelementptr inbounds ([25 x i8], ptr @secret, i64 0, i64 2), %a ], [ @secret, %b ]
  %v = load i8, ptr %p, align 1
  ret i8 %v
}
