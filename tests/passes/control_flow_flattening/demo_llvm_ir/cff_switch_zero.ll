; ModuleID = 'cff_switch_zero_demo'
; 无 case 的原生 switch 在 max_native_switch_cases = 0 时也应整函数跳过。

define i32 @empty_switch(i32 %x) {
entry:
  switch i32 %x, label %d []
d:
  ret i32 7
}
