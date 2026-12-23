; tests/passes/rust_remove_panic/demo_llvm_ir/thread_panicking.ll
; `std::thread::panicking` 叶子是 `panicking` 且返回 i1，不是 panic 入口。

define i1 @_ZN3std6thread9panicking17h1234567890abcdefE() {
entry:
  ret i1 false
}

define i1 @caller() {
entry:
  %p = call i1 @_ZN3std6thread9panicking17h1234567890abcdefE()
  ret i1 %p
}
