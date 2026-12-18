; ModuleID = 'cff_helper_partial_demo'
; 模块中只有一个 helper 定义 + 其余声明时，应视为不完整 helper 集合并跳过
; 平坦化，避免符号冲突或未定义调用。

define i32 @_llvm_cff_splitmix64_peek(ptr %state) {
  ret i32 0
}

declare void @_llvm_cff_splitmix64_init(ptr, i64, i64)
declare i32 @_llvm_cff_splitmix64_consume(ptr)

define i32 @f(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  %ra = add i32 %x, 1
  br label %j
b:
  %rb = sub i32 %x, 1
  br label %j
j:
  %r = phi i32 [ %ra, %a ], [ %rb, %b ]
  ret i32 %r
}
