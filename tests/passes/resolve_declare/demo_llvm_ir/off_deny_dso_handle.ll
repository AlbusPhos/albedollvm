; tests/passes/resolve_declare/demo_llvm_ir/off_deny_dso_handle.ll
;
; __dso_handle 由链接器/CRT 提供，运行期无法 dlsym；即使 whitelist = "off"
; 也必须命中永久拒绝名单并保持原声明。

target triple = "x86_64-unknown-linux-gnu"

@__dso_handle = external global ptr

define ptr @use_dso_handle() {
entry:
  %p = load ptr, ptr @__dso_handle
  ret ptr %p
}
