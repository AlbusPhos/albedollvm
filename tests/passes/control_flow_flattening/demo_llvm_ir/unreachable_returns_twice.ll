source_filename = "unreachable_returns_twice.ll"

; 不可达块应先删除；随后因 returns_twice 调用点跳过，不得平坦化。

declare i32 @setjmp_like(i32) returns_twice

define i32 @rt_with_dead(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %pos, label %neg
pos:
  %r = call i32 @setjmp_like(i32 %x)
  ret i32 %r
neg:
  ret i32 0
dead:
  %u = add i32 %x, 1
  ret i32 %u
}
