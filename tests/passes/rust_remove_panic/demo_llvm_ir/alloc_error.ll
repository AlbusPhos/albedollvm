; tests/passes/rust_remove_panic/demo_llvm_ir/alloc_error.ll
; `handle_alloc_error` 的 mangled 名不含 panic / error_handler，仍须进入 demangle。
; 无 `::` 的 `__rust_alloc_error_handler` 命中叶子表时直接视为入口。

declare void @_ZN5alloc5alloc18handle_alloc_error17h1234567890abcdefE(i64)
declare void @__rust_alloc_error_handler(i64)

define void @oom(i64 %size) {
entry:
  call void @_ZN5alloc5alloc18handle_alloc_error17h1234567890abcdefE(i64 %size)
  ret void
}

define void @handler(i64 %size) {
entry:
  call void @__rust_alloc_error_handler(i64 %size)
  ret void
}
