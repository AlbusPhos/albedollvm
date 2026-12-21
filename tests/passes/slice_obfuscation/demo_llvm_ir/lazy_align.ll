source_filename = "lazy_align.ll"

@arr = internal constant [16 x i8] c"sk-live-0123456\00", align 1

declare void @consume(ptr align 16)

define i8 @direct_load() {
entry:
  %v = load i8, ptr @arr, align 16
  ret i8 %v
}

define i8 @gep_load(i64 %i) {
entry:
  %p = getelementptr inbounds i8, ptr @arr, i64 %i
  %v = load i8, ptr %p, align 16
  ret i8 %v
}

define void @call_arg() {
entry:
  call void @consume(ptr align 16 @arr)
  ret void
}
