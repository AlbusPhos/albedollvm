; ModuleID = 'stack_call_safety.ll'
;
; 用例覆盖：声明式 memcpy 参数、不捕获指针的 operand bundle、
; musttail 调用本身、以及函数内无关的 musttail 调用。
source_filename = "stack_call_safety.ll"

@secret_mem = internal constant [16 x i8] c"sk-live-mem-000\00", align 1
@secret_bundle = internal constant [15 x i8] c"sk-live-bundle\00", align 1
@secret_musttail = internal constant [16 x i8] c"sk-live-mustail\00", align 1
@secret_unrelated = internal constant [16 x i8] c"sk-live-unrel00\00", align 1

declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg)
declare i8 @sink_nocapture(ptr nocapture)

define void @use_memcpy(ptr %dst) {
entry:
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr align 1 @secret_mem, i64 16, i1 false)
  ret void
}

define i8 @use_bundle(i32 %x) {
entry:
  %r = call i8 @sink_nocapture(ptr nocapture @secret_bundle) [ "deopt"(i32 %x) ]
  ret i8 %r
}

define i8 @use_musttail(ptr %unused) {
entry:
  %v = musttail call i8 @sink_nocapture(ptr @secret_musttail)
  ret i8 %v
}

define i8 @use_unrelated_musttail(ptr %x) {
entry:
  %loaded = load i8, ptr @secret_unrelated, align 1
  %r = musttail call i8 @sink_nocapture(ptr %x)
  ret i8 %r
}
