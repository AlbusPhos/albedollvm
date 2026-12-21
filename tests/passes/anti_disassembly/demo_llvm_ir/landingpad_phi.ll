source_filename = "landingpad_phi.ll"
target triple = "x86_64-unknown-linux-gnu"

declare void @may_unwind()
declare i32 @__gxx_personality_v0(...)

define void @lpad_phi_fn() personality ptr @__gxx_personality_v0 {
entry:
  invoke void @may_unwind() to label %ok unwind label %lp
ok:
  ret void
lp:
  %phi = phi i32 [ 1, %entry ]
  %e = landingpad { ptr, i32 } cleanup
  %use = add i32 %phi, 0
  resume { ptr, i32 } %e
}
