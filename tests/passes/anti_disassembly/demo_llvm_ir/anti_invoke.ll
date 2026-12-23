; tests/passes/anti_disassembly/demo_llvm_ir/anti_invoke.ll
;
; 异常路径与 musttail 安全门控样本：
; - invoke_entry_fn: 入口块以 invoke 终结，应支持入口注入；
; - invoke_middle_fn: 非入口块以 invoke 终结，应支持中间注入；
; - musttail_middle_fn: 非入口块含 musttail，中间注入应插在 musttail 之前；
; - landingpad_br_fn: 以 br 终结的 landingpad 块允许在 landingpad 之后注入。

target triple = "x86_64-unknown-linux-gnu"

declare void @may_unwind()
declare i32 @__gxx_personality_v0(...)
declare i32 @sink(i32)

define void @invoke_entry_fn() personality ptr @__gxx_personality_v0 {
entry:
  invoke void @may_unwind() to label %ok unwind label %lp
ok:
  ret void
lp:
  %e = landingpad { ptr, i32 } cleanup
  resume { ptr, i32 } %e
}

define void @invoke_middle_fn() personality ptr @__gxx_personality_v0 {
entry:
  br label %middle
middle:
  invoke void @may_unwind() to label %ok unwind label %lp
ok:
  unreachable
lp:
  %e = landingpad { ptr, i32 } cleanup
  resume { ptr, i32 } %e
}

define i32 @musttail_middle_fn(i32 %x) {
entry:
  br label %tail
tail:
  %r = musttail call i32 @sink(i32 %x)
  ret i32 %r
}

define void @landingpad_br_fn() personality ptr @__gxx_personality_v0 {
entry:
  invoke void @may_unwind() to label %ok unwind label %lp
ok:
  ret void
lp:
  %e = landingpad { ptr, i32 } cleanup
  br label %handler
handler:
  ret void
}
