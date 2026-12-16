; tests/passes/resolve_declare/demo_llvm_ir/resolve.ll
; ResolveDeclare pass 的端到端 IR 样例（混合架构）：
; - 白名单内的普通非变参强符号函数（malloc / free / getenv / atoi）原地改写为
;   `define internal` 跳板（直接 tail call 解析结果，失败由 PrintAndTrap 解析桩处理），
;   调用点、PHI、全局函数指针表与 ConstantExpr 均无需改动；
; - 变参函数（printf）、弱符号（pthread_atfork）、returns_twice（setjmp）、
;   自定义 section（strdup）、外部全局数据（environ）与 `__imp_*` 导入指针槽
;   （__imp_getenv）走指令级操作数替换兜底；
; - dso_local（calloc）与 hidden（realloc）声明固定跳过；
; - Mangled 声明与白名单之外的普通 C 符号（my_dso_local_fn / pure_lookup）
;   由「系统 C ABI 白名单」闸门拦截，保持原导入。

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@environ = external global ptr
@__imp_getenv = external global ptr

; 全局初始化器引用 getenv：跳板路径下可直接引用 internal 跳板定义，无需保留 declare。
@keep_table = global [1 x ptr] [ptr @getenv]

declare ptr @malloc(i64 noundef)
declare void @free(ptr noundef)
declare ptr @getenv(ptr noundef)
declare i32 @printf(ptr noundef, ...)
declare extern_weak ptr @pthread_atfork(ptr noundef, ptr noundef, ptr noundef)
declare dso_local ptr @calloc(i64 noundef, i64 noundef)
declare hidden ptr @realloc(ptr noundef, i64 noundef)
declare void @_RNvNtCs1234_4core3ptr13drop_in_place(ptr noundef)

; 携带 nocallback / memory(none) / speculatable / willreturn / nosync 的声明，
; 转换为跳板定义后这些属性必须被剥离，nounwind / uwtable 等安全属性应保留。
declare ptr @atoi(ptr noundef) #0

; returns_twice（如 setjmp）禁止走跳板路径，必须保留 declare 走指令级兜底。
declare ptr @setjmp(ptr noundef) #1

; 名字中包含 `dso_local` 子串的 Mangled 符号不应被误判为 dso_local。
declare ptr @_ZN9dso_local3fooEv()

; 白名单之外的普通 C ABI 符号：由白名单闸门拦截（不是 dso_local 误判）。
declare ptr @my_dso_local_fn(i64 noundef)
declare ptr @pure_lookup(i64 noundef)

; 带自定义 section 的声明不能原地转为定义（跳板代码会被放进该节区）。
declare ptr @strdup(ptr noundef) section ".custom_text"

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
  %weak = call ptr @pthread_atfork(ptr null, ptr null, ptr null)
  %local = call ptr @calloc(i64 1, i64 2)
  %hidden = call ptr @realloc(ptr null, i64 2)
  call void @_RNvNtCs1234_4core3ptr13drop_in_place(ptr %mem)
  call void @free(ptr %mem)
  %r = call ptr @malloc(i64 %n)
  call void @free(ptr %r)
  %pf = call i32 (ptr, ...) @printf(ptr null)
  %pl = call ptr @atoi(ptr null)
  %sj = call ptr @setjmp(ptr null)
  %ds = call ptr @_ZN9dso_local3fooEv()
  %sec = call ptr @strdup(ptr null)
  %dsl = call ptr @my_dso_local_fn(i64 5)
  %pure = call ptr @pure_lookup(i64 6)
  ret i32 0
}

define ptr @load_import_slot() {
entry:
  %p = load ptr, ptr @__imp_getenv, align 8
  ret ptr %p
}
