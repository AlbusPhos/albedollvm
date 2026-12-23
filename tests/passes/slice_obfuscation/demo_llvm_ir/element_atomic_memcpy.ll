source_filename = "element_atomic_memcpy.ll"

@arr = internal constant [16 x i8] c"sk-live-0123456\00", align 1

declare void @llvm.memcpy.element.unordered.atomic.p0.p0.i64(ptr, ptr, i64, i32)

define void @copy_out(ptr %dst) {
entry:
  call void @llvm.memcpy.element.unordered.atomic.p0.p0.i64(ptr align 4 %dst, ptr align 4 @arr, i64 4, i32 4)
  ret void
}
