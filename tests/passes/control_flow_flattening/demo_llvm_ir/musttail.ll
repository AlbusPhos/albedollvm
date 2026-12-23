source_filename = "musttail.ll"

declare i32 @sink_tail(i32)

define i32 @musttail_fn(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  %v = add i32 %x, 1
  %r = musttail call i32 @sink_tail(i32 %v)
  ret i32 %r
b:
  ret i32 0
}
