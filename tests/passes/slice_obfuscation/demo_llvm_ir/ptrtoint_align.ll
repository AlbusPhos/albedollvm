source_filename = "ptrtoint_align.ll"

@arr = internal constant [16 x i8] c"sk-live-0123456\00", align 1

define i8 @ptrtoint_load() {
entry:
  %i = ptrtoint ptr @arr to i64
  %p = inttoptr i64 %i to ptr
  %v = load i8, ptr %p, align 16
  ret i8 %v
}
