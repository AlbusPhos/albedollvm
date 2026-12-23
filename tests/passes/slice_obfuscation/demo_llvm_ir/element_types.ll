source_filename = "element_types.ll"

@floats = internal constant [2 x float] [float 1.000000e+00, float 2.000000e+00], align 4
@bits = internal constant [8 x i1] [i1 1, i1 0, i1 1, i1 0, i1 1, i1 0, i1 1, i1 0], align 1

define ptr @keep() {
entry:
  ret ptr @floats
}
