; ModuleID = 'cfe_side_effects'
; 垃圾块克隆池包含内存读写与外部调用等副作用指令，且不得产生非法 IR。

declare i32 @callee(i32)

define i32 @effects_fn(i32 %x) {
entry:
  %slot = alloca i32, align 4
  store i32 %x, ptr %slot, align 4
  %v1 = load i32, ptr %slot, align 4
  %r1 = call i32 @callee(i32 %v1)
  store i32 %r1, ptr %slot, align 4
  %v2 = load i32, ptr %slot, align 4
  %r2 = call i32 @callee(i32 %v2)
  store i32 %v2, ptr %slot, align 4
  br label %done

done:
  ret i32 %r2
}

define i32 @div_fn(i32 %x) {
entry:
  %d1 = sdiv i32 %x, 5
  %d2 = udiv i32 %d1, 7
  %d3 = srem i32 %d2, 11
  %d4 = urem i32 %d3, 13
  %d5 = sdiv i32 %d4, 17
  %d6 = urem i32 %d5, 19
  br label %exit

exit:
  ret i32 %d6
}
