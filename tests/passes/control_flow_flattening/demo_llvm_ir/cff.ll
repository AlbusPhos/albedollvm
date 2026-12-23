; ModuleID = 'cff_demo'
; 场景覆盖：
; - loopy: 循环 + PHI/跨块值，应被平坦化
; - choose: 原生 switch + join PHI，应被平坦化并改写 switch 终结符
; - small: 单基本块函数，应跳过
; - eh_func: invoke/landingpad EH 函数，岛保留、普通区域照常平坦化

declare i32 @sink(i32)
declare i32 @__gxx_personality_v0(...)

define i32 @loopy(i32 %n) {
entry:
  br label %loop

loop:
  %i = phi i32 [ 0, %entry ], [ %inext, %loop ]
  %acc = phi i32 [ 0, %entry ], [ %accnext, %loop ]
  %inext = add i32 %i, 1
  %accnext = add i32 %acc, %inext
  %done = icmp uge i32 %inext, %n
  br i1 %done, label %exit, label %loop

exit:
  %r = call i32 @sink(i32 %accnext)
  ret i32 %r
}

define i32 @choose(i32 %x) {
entry:
  switch i32 %x, label %default [
    i32 0, label %a
    i32 1, label %b
    i32 2, label %c
  ]

a:
  %ra = add i32 %x, 10
  br label %join

b:
  %rb = mul i32 %x, 3
  br label %join

c:
  %rc = xor i32 %x, 7
  br label %join

default:
  %rd = sub i32 %x, 1
  br label %join

join:
  %res = phi i32 [ %ra, %a ], [ %rb, %b ], [ %rc, %c ], [ %rd, %default ]
  ret i32 %res
}

define i32 @small(i32 %x) {
entry:
  %a = add i32 %x, 1
  ret i32 %a
}

define i32 @eh_func(i32 %x) personality ptr @__gxx_personality_v0 {
entry:
  %r = invoke i32 @sink(i32 %x) to label %ok unwind label %lp

ok:
  ret i32 %r

lp:
  %l = landingpad { ptr, i32 }
          cleanup
  resume { ptr, i32 } %l
}
