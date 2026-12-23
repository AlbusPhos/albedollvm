source_filename = "eh_cleanup_open.ll"

; 约 24 块的未闭环 Itanium cleanup：应跳过且不生成调度器。
; blocks = 24: entry + 21 chain + lp + join
; lp 支配的区域经 join 回到普通控制流，cleanup 未闭环。

declare void @may_throw()
declare i32 @__gxx_personality_v0(...)

define i32 @unclosed(i32 %x) personality ptr @__gxx_personality_v0 {
entry:
  invoke void @may_throw()
          to label %b0 unwind label %lp
b0:
  br label %b1
b1:
  br label %b2
b2:
  br label %b3
b3:
  br label %b4
b4:
  br label %b5
b5:
  br label %b6
b6:
  br label %b7
b7:
  br label %b8
b8:
  br label %b9
b9:
  br label %b10
b10:
  br label %b11
b11:
  br label %b12
b12:
  br label %b13
b13:
  br label %b14
b14:
  br label %b15
b15:
  br label %b16
b16:
  br label %b17
b17:
  br label %b18
b18:
  br label %b19
b19:
  br label %b20
b20:
  br label %join
lp:
  %l = landingpad { ptr, i32 }
          cleanup
  br label %join
join:
  ret i32 %x
}
