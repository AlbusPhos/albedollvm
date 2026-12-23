; ModuleID = 'bbs_demo'
; 场景覆盖：
; - long_straight: 长直块，应被切分
; - loopy: 循环块 + PHI，应被切分且 PHI 前驱正确更新
; - eh_func: 含 invoke/landingpad，invoke 之前的序列与 ok 块正常切分，landingpad 保持在块首
; - small: 指令数低于内部常量 MIN_BLOCK_INSTS = 4，不应被切分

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

declare void @llvm.va_start(ptr)
declare void @llvm.va_end(ptr)

@edge_arr = internal constant [4 x i32] [i32 10, i32 20, i32 30, i32 40]
$comdat_fn = comdat any

define i32 @empty_fn() {
entry:
  ret i32 0
}

define i32 @switch_phi(i32 %x) {
entry:
  %a1 = add i32 %x, 1
  %a2 = mul i32 %a1, 7
  %a3 = xor i32 %a2, 99991
  %a4 = shl i32 %a3, 1
  %a5 = and i32 %a4, 3
  switch i32 %a5, label %def [
    i32 0, label %case0
    i32 1, label %case1
    i32 2, label %case2
  ]

case0:
  %v0 = add i32 %x, 100
  br label %merge

case1:
  %v1 = mul i32 %x, 5
  br label %merge

case2:
  %v2 = xor i32 %x, 77
  br label %merge

def:
  br label %merge

merge:
  %m = phi i32 [ %v0, %case0 ], [ %v1, %case1 ], [ %v2, %case2 ], [ %x, %def ]
  %r = call i32 @sink(i32 %m)
  ret i32 %r
}

define i32 @constexpr_fn(i32 %x) {
entry:
  %v = load i32, ptr getelementptr inbounds ([4 x i32], ptr @edge_arr, i64 0, i64 1)
  %a1 = add i32 %v, %x
  %a2 = mul i32 %a1, 3
  %a3 = xor i32 %a2, 12345
  %a4 = shl i32 %a3, 2
  %a5 = and i32 %a4, 65535
  %r = call i32 @sink(i32 %a5)
  ret i32 %r
}

define i32 @varargs_fn(i32 %x, ...) {
entry:
  %ap = alloca ptr
  %apc = bitcast ptr %ap to ptr
  call void @llvm.va_start(ptr %apc)
  %a1 = add i32 %x, 1
  %a2 = mul i32 %a1, 3
  %a3 = xor i32 %a2, 305419896
  %v = va_arg ptr %ap, i32
  %a4 = add i32 %a3, %v
  %a5 = shl i32 %a4, 2
  %a6 = and i32 %a5, 65535
  call void @llvm.va_end(ptr %apc)
  %r = call i32 @sink(i32 %a6)
  ret i32 %r
}

define i32 @musttail_fn(i32 %x) {
entry:
  %a1 = add i32 %x, 1
  %a2 = mul i32 %a1, 3
  %a3 = xor i32 %a2, 4242
  %a4 = shl i32 %a3, 2
  %a5 = and i32 %a4, 65535
  %r = musttail call i32 @sink(i32 %a5)
  ret i32 %r
}

define i32 @comdat_fn(i32 %x) comdat {
entry:
  %a1 = add i32 %x, 1
  %a2 = mul i32 %a1, 3
  %a3 = xor i32 %a2, 777
  %a4 = shl i32 %a3, 2
  %a5 = and i32 %a4, 65535
  %r = call i32 @sink(i32 %a5)
  ret i32 %r
}

declare i32 @__CxxFrameHandler3(...)
declare void @may_throw()
declare void @cleanup()

; 含 invoke 终结符的块： invoke 之前的指令序列可切，invoke 留在尾块。
define i32 @invoke_long(i32 %x) personality ptr @__gxx_personality_v0 {
entry:
  %a1 = add i32 %x, 1
  %a2 = mul i32 %a1, 3
  %a3 = xor i32 %a2, 7
  %a4 = shl i32 %a3, 2
  %r = invoke i32 @sink(i32 %a4) to label %ok unwind label %lp
ok:
  ret i32 %r
lp:
  %l = landingpad { ptr, i32 }
          cleanup
  resume { ptr, i32 } %l
}

; callbr 终结符：终结符留在尾块，间接目标块不变。
define void @callbr_fn(i32 %x) {
entry:
  %a1 = add i32 %x, 1
  %a2 = mul i32 %a1, 3
  %a3 = xor i32 %a2, 9
  %a4 = shl i32 %a3, 2
  callbr void asm sideeffect "", "i,!i"(ptr blockaddress(@callbr_fn, %indirect))
          to label %fallback [label %indirect]
fallback:
  ret void
indirect:
  ret void
}

; 恰好 MIN_BLOCK_INSTS 条可切指令。
define i32 @four_inst_fn(i32 %x) {
entry:
  %a1 = add i32 %x, 1
  %a2 = mul i32 %a1, 3
  %a3 = xor i32 %a2, 5
  %a4 = shl i32 %a3, 2
  ret i32 %a4
}

; landingpad 块：pad 之后的后缀可切，pad 保持在块首。
define i32 @eh_pad_long(i32 %x) personality ptr @__gxx_personality_v0 {
entry:
  %r = invoke i32 @sink(i32 %x) to label %ok unwind label %lp
ok:
  ret i32 %r
lp:
  %l = landingpad { ptr, i32 }
          cleanup
  %e0 = extractvalue { ptr, i32 } %l, 0
  %e1 = extractvalue { ptr, i32 } %l, 1
  %c0 = icmp ne ptr %e0, null
  %c1 = icmp ne i32 %e1, 0
  %c2 = and i1 %c0, %c1
  br i1 %c2, label %lp2, label %lp3
lp2:
  resume { ptr, i32 } %l
lp3:
  resume { ptr, i32 } %l
}

; WinEH cleanuppad 块：pad 之后的后缀可切，cleanupret 留在尾块。
define void @win_eh_pad() personality ptr @__CxxFrameHandler3 {
entry:
  invoke void @may_throw() to label %normal unwind label %pad
normal:
  ret void
pad:
  %tok = cleanuppad within none []
  call void @cleanup() [ "funclet"(token %tok) ]
  call void @cleanup() [ "funclet"(token %tok) ]
  call void @cleanup() [ "funclet"(token %tok) ]
  call void @cleanup() [ "funclet"(token %tok) ]
  cleanupret from %tok unwind to caller
}
