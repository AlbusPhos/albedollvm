; SPDX-License-Identifier: MPL-2.0
;
; ELF 目标下字面量 `__imp_` 前缀不属于 COFF 导入槽语义，不得剥离为 `getenv`；
; 其 lookup 名保持 `__imp_getenv`，未命中 ELF 白名单，声明应保持原导入。

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

@__imp_getenv = external global ptr

define ptr @load_slot() {
entry:
  %p = load ptr, ptr @__imp_getenv, align 8
  ret ptr %p
}
