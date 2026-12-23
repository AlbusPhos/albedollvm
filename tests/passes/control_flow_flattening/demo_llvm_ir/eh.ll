source_filename = "eh.ll"

; Itanium EH 样本：invoke/landingpad/resume 作为“岛”保留，普通区域照常平坦化。

declare i32 @sink(i32)
declare void @may_throw()
declare i32 @__gxx_personality_v0(...)

; invoke 结果经 PHI 进入正常路径；pad 块含 PHI 并以 resume 结束。
define i32 @eh_phi(i32 %x) personality ptr @__gxx_personality_v0 {
entry:
  %r = invoke i32 @sink(i32 %x)
          to label %ok unwind label %lp
ok:
  %p = phi i32 [ %r, %entry ]
  %q = add i32 %p, 1
  ret i32 %q
lp:
  %v = phi i32 [ %x, %entry ]
  %l = landingpad { ptr, i32 }
          cleanup
  %w = add i32 %v, 2
  resume { ptr, i32 } %l
}

; pad 块以条件分支进入正常/重抛两条路径。
define i32 @eh_cleanup(i32 %x) personality ptr @__gxx_personality_v0 {
entry:
  %r = invoke i32 @sink(i32 %x)
          to label %ok unwind label %lp
ok:
  ret i32 %r
lp:
  %l = landingpad { ptr, i32 }
          cleanup
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %clean, label %rethrow
clean:
  %z = add i32 %x, 5
  ret i32 %z
rethrow:
  resume { ptr, i32 } %l
}

; pad 块内再次 invoke（嵌套异常）。
define i32 @eh_nested(i32 %x) personality ptr @__gxx_personality_v0 {
entry:
  invoke void @may_throw()
          to label %ok unwind label %lp
ok:
  ret i32 %x
lp:
  %l = landingpad { ptr, i32 }
          cleanup
  %r2 = invoke i32 @sink(i32 %x)
          to label %ok2 unwind label %lp2
ok2:
  %q = add i32 %r2, 1
  ret i32 %q
lp2:
  %l2 = landingpad { ptr, i32 }
          cleanup
  resume { ptr, i32 } %l2
}
