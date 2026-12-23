; tests/passes/rust_remove_panic/demo_llvm_ir/exit_varargs.ll
; 模块已声明变参 `void @exit(i32, ...)`：按原声明签名调用并传入退出码。

declare void @exit(i32, ...)
declare void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()

define void @caller() {
entry:
  call void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()
  ret void
}
