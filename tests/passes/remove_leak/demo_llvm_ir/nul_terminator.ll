source_filename = "nul_terminator.ll"

@src = private unnamed_addr constant [8 x i8] c"src/abc\00", align 1

define ptr @keep_alive() {
entry:
  ret ptr @src
}
