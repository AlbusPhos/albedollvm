source_filename = "anti_funclet.ll"
target triple = "x86_64-unknown-linux-gnu"

declare void @may_throw()
declare i32 @__CxxFrameHandler3(...)

define void @funclet_fn() personality ptr @__CxxFrameHandler3 {
entry:
  invoke void @may_throw() to label %ok unwind label %catch.dispatch
catch.dispatch:
  %cs = catchswitch within none [label %handler] unwind to caller
handler:
  %cp = catchpad within %cs [ptr null, i32 64, ptr null]
  br label %middle
middle:
  %x = add i32 1, 2
  br label %body
body:
  catchret from %cp to label %ok
ok:
  ret void
}
