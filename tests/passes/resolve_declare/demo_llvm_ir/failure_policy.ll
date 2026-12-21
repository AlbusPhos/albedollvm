; SPDX-License-Identifier: MPL-2.0
;
; 同一 lookup 名（getenv）同时存在强导入（带优化后缀的声明）与 extern_weak 函数声明：
; 必须按「符号名 + 失败策略」拆分为两个解析桩，强弱语义互不污染。

target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare ptr @getenv.cold(ptr noundef)
declare extern_weak ptr @getenv(ptr noundef)

define ptr @strong_ptr() {
entry:
  ret ptr @getenv.cold
}

define ptr @weak_ptr() {
entry:
  ret ptr @getenv
}
