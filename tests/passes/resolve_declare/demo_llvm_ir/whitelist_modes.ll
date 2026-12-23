; tests/passes/resolve_declare/demo_llvm_ir/whitelist_modes.ll
; 白名单模式与 dso_local 开关：
; - pure_lookup 是白名单之外的普通 C 符号；
; - calloc 是白名单内但标记 dso_local 的声明；
; - malloc 是白名单内普通声明（各模式都应解析）。

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare ptr @pure_lookup(i64 noundef)
declare dso_local ptr @calloc(i64 noundef, i64 noundef)
declare ptr @malloc(i64 noundef)

define ptr @use_all() {
entry:
  %pure = call ptr @pure_lookup(i64 1)
  %calloc = call ptr @calloc(i64 1, i64 2)
  %malloc = call ptr @malloc(i64 8)
  ret ptr %malloc
}
