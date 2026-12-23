; tests/passes/rust_remove_panic/demo_llvm_ir/same_block_calls.ll
; 同一基本块两次直接调用同一 panic 符号。改写必须两处都变成终止调用，
; 不能在删除同块后续指令后访问已脱离 parent 的快照。

declare void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()

define void @caller() {
entry:
  call void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()
  call void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()
  ret void
}
