; tests/demo/src/resolve.ll
; ResolveDeclare pass 的端到端 IR 样例（混合架构）：
; - 普通非变参强符号函数（malloc / free / getenv）原地改写为 `define internal` 跳板，
;   调用点、PHI、全局函数指针表与 ConstantExpr 均无需改动；
; - 变参函数（printf）、弱符号（maybe_missing）与外部全局数据（environ / __imp_*）
;   走指令级操作数替换兜底；
; - Mangled / dso_local / hidden 声明默认不处理。

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@environ = external global ptr
@__imp_slot_only = external global ptr

; 全局初始化器引用 getenv：跳板路径下可直接引用 internal 跳板定义，无需保留 declare。
@keep_table = global [1 x ptr] [ptr @getenv]

declare ptr @malloc(i64 noundef)
declare void @free(ptr noundef)
declare ptr @getenv(ptr noundef)
declare i32 @printf(ptr noundef, ...)
declare extern_weak ptr @maybe_missing(ptr noundef)
declare dso_local ptr @local_static_impl(i64 noundef)
declare hidden ptr @hidden_static_impl(i64 noundef)
declare void @_RNvNtCs1234_4core3ptr13drop_in_place(ptr noundef)

; 携带 nocallback / memory(none) / speculatable / willreturn / nosync 的声明，
; 转换为跳板定义后这些属性必须被剥离，nounwind / uwtable 等安全属性应保留。
declare ptr @pure_lookup(i64 noundef) #0

; returns_twice（如 setjmp）禁止走跳板路径，必须保留 declare 走指令级兜底。
declare ptr @setjmp_like(ptr noundef) #1

; 名字中包含 `dso_local` 子串的 Mangled 符号不应被误判为 dso_local。
declare ptr @_ZN9dso_local3fooEv()

; 名字中包含 `dso_local` 子串的普通 C ABI 符号同样不应被误判（整词匹配验证）。
declare ptr @my_dso_local_fn(i64 noundef)

; 带自定义 section 的声明不能原地转为定义（跳板代码会被放进该节区）。
declare ptr @sectioned_import(i64 noundef) section ".custom_text"

attributes #0 = { nocallback memory(none) speculatable willreturn nosync nounwind uwtable }
attributes #1 = { returns_twice nounwind }

define ptr @pick(i1 %c) {
entry:
  br i1 %c, label %left, label %right

left:
  br label %merge

right:
  br label %merge

merge:
  %fn = phi ptr [ @malloc, %left ], [ @free, %right ]
  ret ptr %fn
}

define i32 @use_all(i64 %n) {
entry:
  %mem = call ptr @malloc(i64 16)
  %env = call ptr @getenv(ptr null)
  %slot = load ptr, ptr @environ, align 8
  %weak = call ptr @maybe_missing(ptr null)
  %local = call ptr @local_static_impl(i64 1)
  %hidden = call ptr @hidden_static_impl(i64 2)
  call void @_RNvNtCs1234_4core3ptr13drop_in_place(ptr %mem)
  call void @free(ptr %mem)
  %r = call ptr @malloc(i64 %n)
  call void @free(ptr %r)
  %pf = call i32 (ptr, ...) @printf(ptr null)
  %pl = call ptr @pure_lookup(i64 3)
  %sj = call ptr @setjmp_like(ptr null)
  %ds = call ptr @_ZN9dso_local3fooEv()
  %sec = call ptr @sectioned_import(i64 4)
  %dsl = call ptr @my_dso_local_fn(i64 5)
  ret i32 0
}

define ptr @load_import_slot() {
entry:
  %p = load ptr, ptr @__imp_slot_only, align 8
  ret ptr %p
}
