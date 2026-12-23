; tests/passes/resolve_declare/demo_llvm_ir/param_attrs.ll
; 参数属性处理：
; - byval / sret / byref 是类型属性，必须从声明逐属性转发到跳板内的调用点；
; - preallocated / inalloca 无法安全转发：拒绝跳板，保留原声明与属性。

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

%struct.S = type { i32, i64 }

; ABI 属性：走跳板路径，转发调用必须携带 byval / sret / byref。
declare void @free(ptr byval(%struct.S) %p)
declare void @memset(ptr sret(%struct.S) %out, i32, i64)
declare i64 @strlen(ptr byref(%struct.S))

; 类型属性无法转发：只能走指令级路径；仅被全局初始化器引用时保留原声明。
declare ptr @malloc(i64, ptr preallocated(i32))
declare ptr @calloc(ptr inalloca(%struct.S))

@fn_table = global [2 x ptr] [ptr @malloc, ptr @calloc]

define i64 @use_all() {
entry:
  call void @free(ptr null)
  call void @memset(ptr null, i32 0, i64 1)
  %len = call i64 @strlen(ptr null)
  ret i64 %len
}
