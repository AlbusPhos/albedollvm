; ModuleID = 'cfe_edges'
; 场景覆盖：
; - cond_fn / cond_phi: 条件分支 trampoline 与 PHI 前驱替换
; - switch_fn / switch_phi_target: switch 目标 trampoline 与 PHI 前驱替换
; - invoke_fn: invoke 正常边 trampoline，unwind / landingpad 保持不变

declare i32 @sink(i32)
declare i32 @__gxx_personality_v0(...)

define i32 @cond_fn(i32 %n) {
entry:
  br label %header

header:
  %i = phi i32 [ 0, %entry ], [ %next, %body ]
  %acc = phi i32 [ 0, %entry ], [ %acc2, %body ]
  %done = icmp uge i32 %i, %n
  br i1 %done, label %exit, label %body

body:
  %a = add i32 %acc, %i
  %b = mul i32 %a, 3
  %next = add i32 %i, 1
  %acc2 = xor i32 %b, 7
  br label %header

exit:
  ret i32 %acc
}

define i32 @cond_phi(i32 %n) {
entry:
  br label %loop

loop:
  %i = phi i32 [ 0, %entry ], [ %next, %back ]
  %c = icmp uge i32 %i, %n
  br i1 %c, label %merge, label %back

back:
  %next = add i32 %i, 1
  br label %loop

merge:
  %res = phi i32 [ %i, %loop ]
  ret i32 %res
}

define i32 @switch_fn(i32 %x) {
entry:
  switch i32 %x, label %def [
    i32 0, label %case0
    i32 1, label %case1
  ]

case0:
  %v0 = add i32 %x, 10
  br label %merge

case1:
  %v1 = mul i32 %x, 2
  br label %merge

def:
  %vd = sub i32 %x, 3
  br label %merge

merge:
  %m = phi i32 [ %v0, %case0 ], [ %v1, %case1 ], [ %vd, %def ]
  ret i32 %m
}

define i32 @switch_phi_target(i32 %x) {
entry:
  switch i32 %x, label %def [
    i32 0, label %merge
    i32 1, label %other
  ]

other:
  %vo = add i32 %x, 5
  br label %merge

def:
  %vd = sub i32 %x, 3
  br label %merge

merge:
  %m = phi i32 [ %x, %entry ], [ %vo, %other ], [ %vd, %def ]
  ret i32 %m
}

define i32 @invoke_fn(i32 %x) personality ptr @__gxx_personality_v0 {
entry:
  %r = invoke i32 @sink(i32 %x) to label %cont unwind label %lp

cont:
  %a = add i32 %r, 1
  %b = mul i32 %a, 3
  ret i32 %b

lp:
  %l = landingpad { ptr, i32 }
          cleanup
  resume { ptr, i32 } %l
}
