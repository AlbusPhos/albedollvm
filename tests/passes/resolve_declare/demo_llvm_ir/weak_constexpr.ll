; SPDX-License-Identifier: MPL-2.0
;
; extern_weak 函数指针存在性检查：Rust std 的
; `__cxa_thread_atexit_impl` 就使用这种 `ptrtoint (ptr @sym to i64)` 形式。
; Pass 必须把 ConstantExpr 重建成运行期 ptrtoint（解析失败返回 null，不 trap），
; 并在替换后删除声明。

declare extern_weak void @pthread_atfork(ptr noundef, ptr noundef, ptr noundef)

define zeroext i1 @probe() {
entry:
  %present = icmp ne i64 ptrtoint (ptr @pthread_atfork to i64), 0
  ret i1 %present
}
