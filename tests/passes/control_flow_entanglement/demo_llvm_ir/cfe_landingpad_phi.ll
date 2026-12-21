; tests/passes/control_flow_entanglement/demo_llvm_ir/cfe_landingpad_phi.ll
;
; 场景：landingpad 块带前导 PHI 时仍须识别为 EH pad 块，不能被选作假边目标。

declare void @may_throw()
declare i32 @__gxx_personality_v0(...)

define void @eh_phi() personality ptr @__gxx_personality_v0 {
entry:
  invoke void @may_throw() to label %ok unwind label %lp
ok:
  ret void
lp:
  %merged = phi i32 [ 0, %entry ]
  %l = landingpad { ptr, i32 } cleanup
  br label %after
after:
  unreachable
}
