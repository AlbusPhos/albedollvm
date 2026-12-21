source_filename = "localescape.ll"

declare void @llvm.localescape(...)

define void @with_localescape(i32 %x) {
entry:
  %slot = alloca i32, align 4
  store i32 %x, ptr %slot
  %a = add i32 %x, 1
  %b = add i32 %a, 2
  %c = add i32 %b, 3
  %d = add i32 %c, 4
  call void (...) @llvm.localescape(ptr %slot)
  %e = add i32 %d, 5
  ret void
}
