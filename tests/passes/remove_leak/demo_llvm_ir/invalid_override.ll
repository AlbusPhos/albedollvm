source_filename = "invalid_override.ll"

@src = private unnamed_addr constant [11 x i8] c"src/abc.rs\00", align 1

define ptr @keep_alive() {
entry:
  ret ptr @src
}
