source_filename = "named_struct.ll"

%struct.S = type { i32, [16 x i8] }

@named = internal constant %struct.S { i32 7, [16 x i8] c"src/hidden/a.rs\00" }, align 4

define ptr @keep_alive() {
entry:
  ret ptr @named
}
