source_filename = "untracked_deriv.ll"

@arr = internal constant [16 x i8] c"sk-live-0123456\00", align 1

define { ptr } @wrap_insertvalue() {
entry:
  %s = insertvalue { ptr } poison, ptr @arr, 0
  ret { ptr } %s
}
