; tests/passes/rust_remove_panic/demo_llvm_ir/invoke.ll
; invoke 形式的 panic 调用点：终止调用插入在原指令前，原 invoke 改为
; unreachable，后继块与 landingpad 保持不变且 IR 通过验证。

declare void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()
declare ptr @rust_eh_personality()

define void @caller() personality ptr @rust_eh_personality {
entry:
  invoke void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE() to label %ok unwind label %lpad

ok:
  ret void

lpad:
  %lp = landingpad { ptr, i32 } cleanup
  resume { ptr, i32 } %lp
}
