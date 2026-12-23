;
; tests/passes/affine_encoding/demo_llvm_ir/i128.ll
;
; AffineEncoding 128 位样本：密钥、模逆与常量读取都走 u128 路径；
; 含超过 64 位的常量与全 1 常量，确保不依赖 LLVMConstIntGetZExtValue 截断。

target triple = "x86_64-unknown-linux-gnu"

define i128 @wide(i128 %x, i128 %y) {
entry:
  %a = add i128 %x, %y
  %b = mul i128 %a, 3
  %c = sub i128 %b, %x
  %d = xor i128 %c, -1
  %e = icmp eq i128 %d, 123456789012345678901234567890
  %z = zext i1 %e to i128
  %r = add i128 %z, %d
  ret i128 %r
}

define i64 @narrow_from_wide(i128 %x) {
entry:
  %t = trunc i128 %x to i64
  %a = add i64 %t, 5
  ret i64 %a
}
