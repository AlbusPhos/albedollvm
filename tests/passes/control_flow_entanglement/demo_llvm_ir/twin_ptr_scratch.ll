; ModuleID = 'twin_ptr_scratch'
; twin_pool 中的 bitcast/ptrtoint 需要 scratch 全局量合成指针操作数；
; 仅含 call 的克隆池不应因被调函数指针操作数误创建 scratch 全局量。

declare i32 @callee(i32)

define i64 @twin_ptr_ops(i64 %x) {
entry:
  %slot = alloca i64, align 8
  store i64 %x, ptr %slot, align 8
  %p = bitcast ptr %slot to ptr
  %i = ptrtoint ptr %p to i64
  br label %next

next:
  ret i64 %i
}

define i32 @call_only(i32 %x) {
entry:
  %r = call i32 @callee(i32 %x)
  br label %done

done:
  ret i32 %r
}
