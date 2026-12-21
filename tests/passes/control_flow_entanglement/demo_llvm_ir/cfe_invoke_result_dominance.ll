; tests/passes/control_flow_entanglement/demo_llvm_ir/cfe_invoke_result_dominance.ll
;
; 场景：unwind 路径上的无条件边不得选择使用 invoke 结果的普通块作为假边真实目标。

declare i32 @h()
declare i32 @__gxx_personality_v0(...)

define i32 @invoke_dom() personality ptr @__gxx_personality_v0 {
entry:
  %v = invoke i32 @h() to label %normal unwind label %lp
normal:
  %x = add i32 %v, 1
  ret i32 %x
lp:
  %l = landingpad { ptr, i32 } cleanup
  br label %cleanup
cleanup:
  br label %after
after:
  resume { ptr, i32 } %l
}
