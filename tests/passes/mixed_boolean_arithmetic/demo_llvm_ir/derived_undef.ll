source_filename = "derived_undef.ll"

define i32 @derived_undef(i1 %c, i32 %x) {
entry:
  br i1 %c, label %a, label %b
a:
  br label %merge
b:
  br label %merge
merge:
  %p = phi i32 [ undef, %a ], [ %x, %b ]
  %r = add i32 %p, %x
  ret i32 %r
}
