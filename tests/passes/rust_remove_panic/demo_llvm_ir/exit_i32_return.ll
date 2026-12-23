; tests/passes/rust_remove_panic/demo_llvm_ir/exit_i32_return.ll
; 模块已声明 `i32 @exit(i32)`：终止调用必须使用该声明自身的函数类型，
; 且不得向该声明追加任何属性。

declare i32 @exit(i32)
declare void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()

define void @caller() {
entry:
  call void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()
  ret void
}
