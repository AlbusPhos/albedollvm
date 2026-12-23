source_filename = "localescape.ll"

declare void @llvm.localescape(...)

define i32 @with_localescape(i32 %x) {
entry:
  %slot = alloca i32, align 4
  store i32 %x, ptr %slot
  %a = add i32 %x, 1
  %b = add i32 %a, 2
  %c = add i32 %b, 3
  %d = add i32 %c, 4
  call void (...) @llvm.localescape(ptr %slot)
  %e = add i32 %d, 5
  br label %body

body:
  %f = add i32 %e, 6
  %g = mul i32 %f, 7
  %h = xor i32 %g, 8
  %i = shl i32 %h, 1
  %j = lshr i32 %i, 2
  %k = and i32 %j, 15
  %l = or i32 %k, 16
  ret i32 %l
}
