source_filename = "select.ll"

define i32 @scalar_select(i1 %c, i32 %a, i32 %b) {
entry:
  %r = select i1 %c, i32 %a, i32 %b
  ret i32 %r
}

define <4 x i32> @vector_select(<4 x i1> %c, <4 x i32> %a, <4 x i32> %b) {
entry:
  %r = select <4 x i1> %c, <4 x i32> %a, <4 x i32> %b
  ret <4 x i32> %r
}

define <vscale x 4 x i32> @scalable_select(<vscale x 4 x i1> %c, <vscale x 4 x i32> %a, <vscale x 4 x i32> %b) {
entry:
  %r = select <vscale x 4 x i1> %c, <vscale x 4 x i32> %a, <vscale x 4 x i32> %b
  ret <vscale x 4 x i32> %r
}

define float @float_select(i1 %c, float %a, float %b) {
entry:
  %r = select i1 %c, float %a, float %b
  ret float %r
}

define ptr @ptr_select(i1 %c, ptr %a, ptr %b) {
entry:
  %r = select i1 %c, ptr %a, ptr %b
  ret ptr %r
}
