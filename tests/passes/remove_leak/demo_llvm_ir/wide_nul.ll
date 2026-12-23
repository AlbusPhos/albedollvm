source_filename = "wide_nul.ll"

@no_nul = internal constant [4 x i32] [i32 115, i32 114, i32 99, i32 47], align 4

@wide16_nul = internal constant [5 x i16] [i16 115, i16 114, i16 99, i16 47, i16 0], align 2

define ptr @keep_alive() {
entry:
  ret ptr @no_nul
}
