; tests/passes/anti_disassembly/demo_llvm_ir/anti.ll
;
; 反反汇编 Pass 的最小 IR 样本。

target triple = "x86_64-unknown-linux-gnu"

declare i32 @sink(i32)

define i32 @target_fn(i32 %x) {
entry:
  %a = add i32 %x, 1
  %b = mul i32 %a, 3
  %c = xor i32 %b, 7
  %r = call i32 @sink(i32 %c)
  ret i32 %r
}

define i32 @excluded_fn(i32 %x) {
entry:
  %a = add i32 %x, 2
  ret i32 %a
}

define i32 @musttail_fn(i32 %x) {
entry:
  %a = add i32 %x, 1
  %r = musttail call i32 @sink(i32 %a)
  ret i32 %r
}

define i32 @indirectbr_fn(i32 %x) {
entry:
  %c = icmp eq i32 %x, 0
  %target = select i1 %c, ptr blockaddress(@indirectbr_fn, %left), ptr blockaddress(@indirectbr_fn, %right)
  indirectbr ptr %target, [label %left, label %right]
left:
  ret i32 1
right:
  ret i32 0
}
