source_filename = "cross_target.ll"
target triple = "x86_64-apple-macosx13.0"

@secret = internal constant [16 x i8] c"sk-live-0123456\00", align 1

define i8 @get() {
entry:
  %v = load i8, ptr @secret, align 1
  ret i8 %v
}
