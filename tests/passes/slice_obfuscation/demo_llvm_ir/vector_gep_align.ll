source_filename = "vector_gep_align.ll"

@arr = internal constant [16 x i8] c"sk-live-0123456\00", align 1

define i8 @vector_index_gep() {
entry:
  %v = getelementptr inbounds i8, ptr @arr, <2 x i64> <i64 0, i64 1>
  %p = extractelement <2 x ptr> %v, i64 0
  %b = load i8, ptr %p, align 16
  ret i8 %b
}
