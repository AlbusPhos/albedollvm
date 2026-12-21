source_filename = "shl_large_shift.ll"

define i64 @shl_large_shift(i64 %x) {
entry:
  %r = shl i64 %x, 4294967296
  ret i64 %r
}
