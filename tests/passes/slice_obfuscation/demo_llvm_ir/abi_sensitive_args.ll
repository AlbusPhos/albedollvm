source_filename = "abi_sensitive_args.ll"

%struct.S = type { i32 }

@sret_secret = internal constant [16 x i8] c"sk-live-sret000\00", align 1
@inalloca_secret = internal constant [16 x i8] c"sk-live-inalloc\00", align 1
@byval_secret = internal constant [16 x i8] c"sk-live-byval00\00", align 1
@prealloc_secret = internal constant [16 x i8] c"sk-live-preallo\00", align 1

declare void @fill_sret(ptr captures(none) sret(%struct.S))
declare void @eat_inalloca(ptr inalloca(%struct.S) captures(none))
declare void @eat_byval(ptr byval(%struct.S) captures(none))
declare void @eat_prealloc(ptr preallocated(%struct.S) captures(none))
declare token @llvm.call.preallocated.setup(i32)

define void @use_sret() {
entry:
  call void @fill_sret(ptr captures(none) sret(%struct.S) @sret_secret)
  ret void
}

define void @use_inalloca() {
entry:
  call void @eat_inalloca(ptr inalloca(%struct.S) captures(none) @inalloca_secret)
  ret void
}

define void @use_byval() {
entry:
  call void @eat_byval(ptr byval(%struct.S) captures(none) @byval_secret)
  ret void
}

define void @use_prealloc() {
entry:
  %tok = call token @llvm.call.preallocated.setup(i32 1)
  call void @eat_prealloc(ptr preallocated(%struct.S) captures(none) @prealloc_secret) [ "preallocated"(token %tok) ]
  ret void
}
