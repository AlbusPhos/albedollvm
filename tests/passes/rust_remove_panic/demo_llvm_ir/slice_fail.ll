; ModuleID = 'slice_fail.ll'
source_filename = "slice_fail.ll"

define void @"core::slice::index::slice_error_fail"() {
entry:
  ret void
}

define void @caller() {
entry:
  call void @"core::slice::index::slice_error_fail"()
  ret void
}
