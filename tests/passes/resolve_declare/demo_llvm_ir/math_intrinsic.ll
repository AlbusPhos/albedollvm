; SPDX-License-Identifier: MPL-2.0
;
; 后端会把 llvm.pow.f64 展开成对 libm `pow` 的调用。开启
; resolve_math_intrinsics 后，Pass 应把内建调用提升为普通 @pow 声明，
; 再改写成 internal 解析跳板。

declare double @llvm.pow.f64(double, double)

define double @powf_user(double %base, double %exp) {
entry:
  %r = call double @llvm.pow.f64(double %base, double %exp)
  ret double %r
}
