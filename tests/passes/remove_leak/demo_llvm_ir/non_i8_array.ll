source_filename = "non_i8_array.ll"

@table = internal constant [4 x i32] [i32 1769104729, i32 1818458221, i32 1818458221, i32 0], align 4
@shorts = internal constant [2 x i16] [i16 24946, i16 25955], align 2
@zero_buf = internal unnamed_addr constant [64 x i8] zeroinitializer, align 1
@undef_buf = internal unnamed_addr constant [64 x i8] undef, align 1

define ptr @keep_alive() {
entry:
  ret ptr @table
}
