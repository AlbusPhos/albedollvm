source_filename = "eh_win.ll"

; WinEH 样本：catchswitch/catchpad/catchret 与 cleanuppad/cleanupret 作为“岛”保留，
; 普通区域照常平坦化。

declare void @may_throw()
declare i32 @__CxxFrameHandler3(...)
declare void @consume(i32)

define i32 @catch_demo(i32 %x) personality ptr @__CxxFrameHandler3 {
entry:
  invoke void @may_throw() to label %ok unwind label %cs
cs:
  %cs1 = catchswitch within none [label %catch] unwind label %cl
catch:
  %cp = catchpad within %cs1 [ptr null, i32 64, ptr null]
  %y = add i32 %x, 1
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %c1, label %c2
c1:
  call void @consume(i32 %y)
  catchret from %cp to label %ok
c2:
  call void @consume(i32 3)
  catchret from %cp to label %ok
cl:
  %clp = cleanuppad within none []
  call void @consume(i32 7)
  cleanupret from %clp unwind to caller
ok:
  %r = phi i32 [ 0, %entry ], [ %y, %c1 ], [ 3, %c2 ]
  ret i32 %r
}

; cleanup 链：cleanupret 的 unwind 边直连下一个 cleanuppad。
define i32 @cleanup_chain(i32 %x) personality ptr @__CxxFrameHandler3 {
entry:
  invoke void @may_throw() to label %ok unwind label %cl1
cl1:
  %p1 = cleanuppad within none []
  %y = add i32 %x, 2
  call void @consume(i32 %y)
  cleanupret from %p1 unwind label %cl2
cl2:
  %p2 = cleanuppad within none []
  call void @consume(i32 9)
  cleanupret from %p2 unwind to caller
ok:
  ret i32 %x
}

; catchswitch 块含被使用的 PHI：PHI 降级 store 落在前驱块，catchswitch 仍为首条非 PHI 指令。
define i32 @catchswitch_phi(i32 %x) personality ptr @__CxxFrameHandler3 {
entry:
  invoke void @may_throw() to label %ok unwind label %cs
cs:
  %pv = phi i32 [ %x, %entry ]
  %cs1 = catchswitch within none [label %catch] unwind to caller
catch:
  %cp = catchpad within %cs1 [ptr null, i32 64, ptr null]
  call void @consume(i32 %pv)
  catchret from %cp to label %ok
ok:
  ret i32 %x
}
