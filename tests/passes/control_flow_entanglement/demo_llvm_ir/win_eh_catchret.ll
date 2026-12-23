source_filename = "win_eh_catchret.ll"

; 外层 cleanuppad 内的 invoke unwind 到 parent 为该 pad 的 catchswitch。
; catchret 的延续块 cont 属于外层 pad，不是无色根块。

declare i32 @__CxxFrameHandler3(...)
declare void @may_throw()
declare void @side()

define void @nested_catchret() personality ptr @__CxxFrameHandler3 {
entry:
  invoke void @may_throw() to label %normal unwind label %cleanup
normal:
  br label %exit
exit:
  ret void
cleanup:
  %outer = cleanuppad within none []
  invoke void @may_throw() [ "funclet"(token %outer) ] to label %cleanup_cont unwind label %cs
cleanup_cont:
  br label %cl_ret
cs:
  %cs1 = catchswitch within %outer [label %handler] unwind to caller
handler:
  %cp = catchpad within %cs1 [ptr null, i32 64, ptr null]
  catchret from %cp to label %cont
cont:
  call void @side() [ "funclet"(token %outer) ]
  br label %cont2
cont2:
  %k = add i32 1, 2
  br label %cl_ret
cl_ret:
  cleanupret from %outer unwind to caller
}
