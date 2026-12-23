; ModuleID = 'cff_unsupported_demo'
; 场景覆盖：
; - dyn_alloca_cross: entry 动态 alloca 跨块使用，切分点保证其留在 entry，应平坦化
; - non_entry_alloca_lifetime: 非 entry 块 alloca 跨块使用并带 lifetime 标记，应跳过
; - inalloca_fn: entry inalloca，应跳过
; - amx_local: x86_amx 值只在块内使用，不参与栈槽降级，应平坦化
; - local_escape: entry 内 llvm.localescape，应跳过
; - returns_twice_caller: 调用 returns_twice 声明，应跳过
; - coro_call: 含 llvm.coro.* 调用，应跳过
; - presplit_fn: presplitcoroutine 函数，应跳过
; - amx_value / amx_aggregate: 跨块 target("x86_amx") 值及聚合值不支持栈槽降级，应跳过而不崩溃
; - alias_rt_caller: 经 GlobalAlias 调用 returns_twice 函数，应跳过
; - dead_phi: 无使用者 PHI 应被清理并正常平坦化
; - normal: 普通函数应被平坦化

declare void @llvm.localescape(...)
declare i32 @setjmp_like(i32) returns_twice
declare void @llvm.coro.resume(ptr)
declare void @llvm.lifetime.start.p0(i64 immarg, ptr nocapture)
declare void @llvm.lifetime.end.p0(i64 immarg, ptr nocapture)

define i32 @dyn_alloca_cross(i64 %n, i32 %x) {
entry:
  %p = alloca i8, i64 %n
  store i32 %x, ptr %p
  br label %next
next:
  %v = load i32, ptr %p
  ret i32 %v
}

define void @inalloca_fn(i32 %x) {
entry:
  %p = alloca inalloca i32
  store i32 %x, ptr %p
  call void @take_inalloca(ptr %p)
  ret void
}

declare void @take_inalloca(ptr)

define i32 @non_entry_alloca_lifetime(i32 %x) {
entry:
  br label %alloc
alloc:
  %p = alloca i32
  call void @llvm.lifetime.start.p0(i64 -1, ptr %p)
  store i32 %x, ptr %p
  br label %use
use:
  %v = load i32, ptr %p
  call void @llvm.lifetime.end.p0(i64 -1, ptr %p)
  ret i32 %v
}

define i32 @local_escape(i32 %x) {
entry:
  %a = alloca i32
  call void (...) @llvm.localescape(ptr %a)
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %t, label %e
t:
  store i32 %x, ptr %a
  ret i32 %x
e:
  ret i32 0
}

define i32 @returns_twice_caller(i32 %x) {
entry:
  %r = call i32 @setjmp_like(i32 %x)
  %c = icmp sgt i32 %r, 0
  br i1 %c, label %a, label %b
a:
  ret i32 %r
b:
  ret i32 %x
}

define i32 @coro_call(i32 %x) {
entry:
  %p = alloca i32
  call void @llvm.coro.resume(ptr %p)
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  ret i32 %x
b:
  ret i32 0
}

define i32 @presplit_fn(i32 %x) presplitcoroutine {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  ret i32 %x
b:
  ret i32 0
}

declare target("x86_amx") @get_tile()
declare void @use_tile(target("x86_amx"))

define i32 @amx_value(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  %t1 = call target("x86_amx") @get_tile()
  br label %j
b:
  %t2 = call target("x86_amx") @get_tile()
  br label %j
j:
  %r = phi target("x86_amx") [ %t1, %a ], [ %t2, %b ]
  call void @use_tile(target("x86_amx") %r)
  ret i32 0
}

define i32 @amx_aggregate(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  %t = call target("x86_amx") @get_tile()
  %s1 = insertvalue { target("x86_amx"), i32 } undef, target("x86_amx") %t, 0
  br label %j
b:
  %s2 = insertvalue { target("x86_amx"), i32 } undef, i32 0, 1
  br label %j
j:
  %s = phi { target("x86_amx"), i32 } [ %s1, %a ], [ %s2, %b ]
  %v = extractvalue { target("x86_amx"), i32 } %s, 1
  ret i32 %v
}

define i32 @amx_local(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  %t = call target("x86_amx") @get_tile()
  call void @use_tile(target("x86_amx") %t)
  br label %j
b:
  br label %j
j:
  ret i32 %x
}

define i32 @alias_rt_impl(i32 %x) returns_twice {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  ret i32 1
b:
  ret i32 0
}

@alias_rt = alias i32(i32), ptr @alias_rt_impl

define i32 @alias_rt_caller(i32 %x) {
entry:
  %r = call i32 @alias_rt(i32 %x)
  %c = icmp sgt i32 %r, 0
  br i1 %c, label %a, label %b
a:
  ret i32 %r
b:
  ret i32 0
}

define i32 @dead_phi(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  br label %join
b:
  br label %join
join:
  %dead = phi i32 [ %x, %a ], [ %x, %b ]
  ret i32 %x
}

define i32 @normal(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  %ra = add i32 %x, 1
  br label %j
b:
  %rb = sub i32 %x, 1
  br label %j
j:
  %r = phi i32 [ %ra, %a ], [ %rb, %b ]
  ret i32 %r
}
