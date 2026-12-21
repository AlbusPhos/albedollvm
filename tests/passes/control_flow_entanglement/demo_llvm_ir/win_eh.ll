source_filename = "win_eh.ll"

declare i32 @__CxxFrameHandler3(...)
declare void @may_throw()
declare void @cleanup()

define void @with_cleanup() personality ptr @__CxxFrameHandler3 {
entry:
  invoke void @may_throw() to label %normal unwind label %pad
normal:
  ret void
pad:
  %tok = cleanuppad within none []
  call void @cleanup() [ "funclet"(token %tok) ]
  cleanupret from %tok unwind to caller
}
