source_filename = "helper_signature_mismatch.ll"

define void @_llvm_cff_splitmix64_init() {
entry:
  ret void
}

define i64 @_llvm_cff_splitmix64_peek() {
entry:
  ret i64 0
}

define i64 @_llvm_cff_splitmix64_consume() {
entry:
  ret i64 0
}

define i32 @f(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %a, label %b
a:
  ret i32 %x
b:
  ret i32 0
}
