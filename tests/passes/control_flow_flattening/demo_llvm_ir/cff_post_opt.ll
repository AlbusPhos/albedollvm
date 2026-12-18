; ModuleID = 'cff_post_opt_demo'
; 平坦化后继续执行 O2，降级栈槽应保持 volatile 而不再被重新提升为
; 带 undef 入边的 SSA PHI。

define i32 @branchy(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %t, label %f
t:
  %a = add i32 %x, 10
  br label %join
f:
  %b = mul i32 %x, 3
  br label %join
join:
  %r = phi i32 [ %a, %t ], [ %b, %f ]
  %z = icmp eq i32 %r, 0
  br i1 %z, label %yes, label %no
yes:
  ret i32 1
no:
  ret i32 %r
}
