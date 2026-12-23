source_filename = "atomic_align_floor.ll"

@arr = internal constant [16 x i8] c"sk-live-0123456\00", align 1

define i32 @atomic_load() {
entry:
  %v = load atomic i32, ptr @arr acquire, align 4
  ret i32 %v
}

define i32 @atomic_rmw() {
entry:
  %old = atomicrmw add ptr @arr, i32 1 monotonic, align 4
  ret i32 %old
}

define { i32, i1 } @atomic_cmpxchg() {
entry:
  %pair = cmpxchg ptr @arr, i32 0, i32 1 monotonic monotonic, align 4
  ret { i32, i1 } %pair
}
