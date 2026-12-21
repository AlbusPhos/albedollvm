source_filename = "twin_vector_div.ll"

define <4 x i32> @vec_div(<4 x i32> %a, <4 x i32> %b) {
entry:
  br label %work
work:
  %q = udiv <4 x i32> %a, %b
  %r = urem <4 x i32> %a, %b
  %s = add <4 x i32> %q, %r
  ret <4 x i32> %s
}
