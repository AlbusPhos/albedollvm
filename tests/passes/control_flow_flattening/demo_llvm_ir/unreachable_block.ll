source_filename = "unreachable_block.ll"

define i32 @dead_intra(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %pos, label %neg
pos:
  ret i32 %x
neg:
  ret i32 0
dead:
  %u = add i32 %v, 1
  %v = add i32 %x, 2
  ret i32 %u
}
