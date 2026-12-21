source_filename = "unreachable_block.ll"

define i32 @unreachable_arith(i32 %x) {
entry:
  %r = add i32 %x, 1
  ret i32 %r
dead:
  %u = add i32 %v, 1
  %v = add i32 %x, 2
  ret i32 %u
}
