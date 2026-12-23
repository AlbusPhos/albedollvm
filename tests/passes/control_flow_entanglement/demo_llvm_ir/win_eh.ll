source_filename = "win_eh.ll"

declare i32 @__CxxFrameHandler3(...)
declare void @may_throw()
declare void @cleanup()

define i32 @with_cleanup(i32 %x) personality ptr @__CxxFrameHandler3 {
entry:
  %a1 = add i32 %x, 1
  %a2 = mul i32 %a1, 3
  %a3 = xor i32 %a2, 7
  invoke void @may_throw() to label %normal unwind label %pad
normal:
  br label %next
next:
  %b1 = add i32 %a3, 2
  %b2 = mul i32 %b1, 5
  br label %done
done:
  ret i32 %b2
pad:
  %tok = cleanuppad within none []
  call void @cleanup() [ "funclet"(token %tok) ]
  call void @cleanup() [ "funclet"(token %tok) ]
  br label %pad_more
pad_more:
  call void @cleanup() [ "funclet"(token %tok) ]
  call void @cleanup() [ "funclet"(token %tok) ]
  br label %pad_end
pad_end:
  br label %pad_ret
pad_ret:
  cleanupret from %tok unwind to caller
}
