; tests/passes/rust_remove_panic/demo_llvm_ir/exit_incompatible.ll
; 模块已声明 `void @exit()`：无法传入退出码，必须改用专有声明
; `@albedollvm.exit(i32)`，不得以错误函数类型调用原声明。

declare void @exit()
declare void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()

define void @caller() {
entry:
  call void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()
  ret void
}
