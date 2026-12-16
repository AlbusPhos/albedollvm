; tests/passes/anti_disassembly/demo_llvm_ir/anti_multi.ll
;
; 多基本块样本：用于验证入口必注与额外中间注入点数量控制。

target triple = "x86_64-unknown-linux-gnu"

declare i32 @sink(i32)

define i32 @multi_fn(i32 %x) {
entry:
  %cmp = icmp eq i32 %x, 0
  br i1 %cmp, label %left, label %right

left:
  %a = add i32 %x, 1
  br label %join

right:
  %b = sub i32 %x, 1
  br label %join

join:
  %p = phi i32 [ %a, %left ], [ %b, %right ]
  %r = call i32 @sink(i32 %p)
  ret i32 %r
}
