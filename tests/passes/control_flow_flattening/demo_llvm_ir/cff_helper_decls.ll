; ModuleID = 'cff_helper_decls_demo'
; 模块中预先存在 helper 声明时，应正常链接定义并完成平坦化，而不是误判
; 为“helper 已存在”并留下未定义调用。

declare void @_llvm_cff_splitmix64_init(ptr, i64, i64)
declare i32 @_llvm_cff_splitmix64_peek(ptr)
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
