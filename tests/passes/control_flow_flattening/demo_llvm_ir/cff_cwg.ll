; ModuleID = 'cff_cwg_demo'
; many_blocks 含 15 个基本块，用于验证 dispatch/规则选择 Cwg64 helper 路径。

define i32 @many_blocks(i32 %x) {
entry:
  %a0 = add i32 %x, 1
  br label %b1

b1:
  %a1 = add i32 %a0, 1
  br label %b2

b2:
  %a2 = add i32 %a1, 1
  br label %b3

b3:
  %a3 = add i32 %a2, 1
  br label %b4

b4:
  %a4 = add i32 %a3, 1
  br label %b5

b5:
  %a5 = add i32 %a4, 1
  br label %b6

b6:
  %a6 = add i32 %a5, 1
  br label %b7

b7:
  %a7 = add i32 %a6, 1
  br label %b8

b8:
  %a8 = add i32 %a7, 1
  br label %b9

b9:
  %a9 = add i32 %a8, 1
  br label %b10

b10:
  %a10 = add i32 %a9, 1
  br label %b11

b11:
  %a11 = add i32 %a10, 1
  br label %b12

b12:
  %a12 = add i32 %a11, 1
  br label %b13

b13:
  %a13 = add i32 %a12, 1
  br label %out

out:
  ret i32 %a13
}

define i32 @small(i32 %x) {
entry:
  ret i32 %x
}

define i32 @loopy(i32 %n) {
entry:
  br label %loop

loop:
  %i = phi i32 [ 0, %entry ], [ %inext, %loop ]
  %inext = add i32 %i, 1
  %done = icmp uge i32 %inext, %n
  br i1 %done, label %exit, label %loop

exit:
  ret i32 %inext
}
