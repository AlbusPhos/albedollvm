source_filename = "nested_constants.ll"

@nested = internal constant { i32, [16 x i8], [2 x [8 x i8]] } { i32 7, [16 x i8] c"src/hidden/a.rs\00", [2 x [8 x i8]] [[8 x i8] c"src/x.rs", [8 x i8] c"src/y.rs"] }, align 1

@wide16 = internal constant [14 x i16] [i16 115, i16 114, i16 99, i16 47, i16 119, i16 105, i16 100, i16 101, i16 46, i16 114, i16 115, i16 0, i16 65, i16 65], align 2

@wide32 = internal constant [12 x i32] [i32 115, i32 114, i32 99, i32 47, i32 120, i32 46, i32 114, i32 115, i32 0, i32 65, i32 65, i32 66], align 4

@wide_unicode = internal constant [4 x i16] [i16 115, i16 114, i16 99, i16 20013], align 2

declare void @sink([16 x i8])

define void @inline_use() {
entry:
  call void @sink([16 x i8] c"src/inline/z.rs\00")
  ret void
}
