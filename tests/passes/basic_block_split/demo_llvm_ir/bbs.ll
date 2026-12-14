; ModuleID = 'bbs_demo'
; 场景覆盖：
; - long_straight: 长直块，应被切分
; - loopy: 循环块 + PHI，应被切分且 PHI 前驱正确更新
; - eh_func: 含 invoke/landingpad，整函数门控跳过
; - small: 指令数低于 min_block_insts，不应被切分

declare i32 @sink(i32)
declare i32 @__gxx_personality_v0(...)

define i32 @long_straight(i32 %x) {
entry:
  %a1 = add i32 %x, 1
  %a2 = mul i32 %a1, 3
  %a3 = xor i32 %a2, 305419896
  %a4 = shl i32 %a3, 2
  %a5 = lshr i32 %a4, 1
  %a6 = and i32 %a5, 65535
  %a7 = or i32 %a6, 16
  %a8 = sub i32 %a7, 7
  %a9 = mul i32 %a8, %a8
  %b1 = icmp ugt i32 %a9, 100
  %b2 = select i1 %b1, i32 %a9, i32 %x
  %c = call i32 @sink(i32 %b2)
  %d = add i32 %c, %a9
  ret i32 %d
}

define i32 @loopy(i32 %n) {
entry:
  br label %loop

loop:
  %i = phi i32 [ 0, %entry ], [ %inext, %loop ]
  %acc = phi i32 [ 0, %entry ], [ %accnext, %loop ]
  %a1 = add i32 %acc, %i
  %a2 = mul i32 %a1, 31
  %a3 = xor i32 %a2, 2654435761
  %a4 = shl i32 %a3, 3
  %inext = add i32 %i, 1
  %accnext = add i32 %a4, %inext
  %done = icmp uge i32 %inext, %n
  br i1 %done, label %exit, label %loop

exit:
  %r = call i32 @sink(i32 %accnext)
  ret i32 %r
}

define i32 @eh_func(i32 %x) personality ptr @__gxx_personality_v0 {
entry:
  %r = invoke i32 @sink(i32 %x) to label %ok unwind label %lp

ok:
  %a = add i32 %r, 1
  %b = mul i32 %a, 3
  %c = xor i32 %b, 7
  %d = shl i32 %c, 2
  %e = and i32 %d, 255
  %f = or i32 %e, 3
  ret i32 %f

lp:
  %l = landingpad { ptr, i32 }
          cleanup
  resume { ptr, i32 } %l
}

define i32 @small(i32 %x) {
entry:
  %a = add i32 %x, 1
  ret i32 %a
}
