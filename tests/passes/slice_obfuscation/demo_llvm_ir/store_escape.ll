; tests/passes/slice_obfuscation/demo_llvm_ir/store_escape.ll
;
; 常量指针作为值写入栈槽、再经内存读回（例如构造 &str / 切片）：该逃逸不是对缓冲区
; 的对齐访问，也不在静态派生链上，不应导致整段常量跳过混淆。

target triple = "x86_64-unknown-linux-gnu"

@arr = internal constant [16 x i8] c"sk-live-0123456\00", align 1

define i8 @store_escape() {
entry:
  %slot = alloca ptr, align 8
  store ptr @arr, ptr %slot, align 8
  %p = load ptr, ptr %slot, align 8
  %v = load i8, ptr %p, align 1
  ret i8 %v
}
