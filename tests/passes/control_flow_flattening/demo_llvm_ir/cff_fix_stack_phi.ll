; ModuleID = 'cff_fix_stack_phi_demo'
; 场景：join 块 PHI 的结果被后续基本块使用，DemotePHIToStack 产生的
; reload 需要第二轮降级；max_fix_stack_iters = 1 应归一到 2 并正常平坦化。

define i32 @phi_cross_use(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  %ra = add i32 %x, 1
  br label %j
b:
  %rb = sub i32 %x, 1
  br label %j
j:
  %r = phi i32 [ %ra, %a ], [ %rb, %b ]
  %c2 = icmp slt i32 %r, 10
  br i1 %c2, label %use, label %exit
use:
  %v = add i32 %r, 5
  ret i32 %v
exit:
  ret i32 %r
}
