; 场景：默认 rich 内部假块拓扑（多出口 60% / 假回边 30% / 1..=3 垃圾块）
; 在大量独立受守卫边上的统计性质验证样本：entry → b1..b40 → done 共 41 条无条件 br。

declare i32 @sink(i32)

define i32 @many_edges(i32 %x) {
entry:
  %a0 = add i32 %x, 0
  br label %b1
b1:
  %a1 = add i32 %x, 1
  br label %b2
b2:
  %a2 = add i32 %x, 2
  br label %b3
b3:
  %a3 = add i32 %x, 3
  br label %b4
b4:
  %a4 = add i32 %x, 4
  br label %b5
b5:
  %a5 = add i32 %x, 5
  br label %b6
b6:
  %a6 = add i32 %x, 6
  br label %b7
b7:
  %a7 = add i32 %x, 7
  br label %b8
b8:
  %a8 = add i32 %x, 8
  br label %b9
b9:
  %a9 = add i32 %x, 9
  br label %b10
b10:
  %a10 = add i32 %x, 10
  br label %b11
b11:
  %a11 = add i32 %x, 11
  br label %b12
b12:
  %a12 = add i32 %x, 12
  br label %b13
b13:
  %a13 = add i32 %x, 13
  br label %b14
b14:
  %a14 = add i32 %x, 14
  br label %b15
b15:
  %a15 = add i32 %x, 15
  br label %b16
b16:
  %a16 = add i32 %x, 16
  br label %b17
b17:
  %a17 = add i32 %x, 17
  br label %b18
b18:
  %a18 = add i32 %x, 18
  br label %b19
b19:
  %a19 = add i32 %x, 19
  br label %b20
b20:
  %a20 = add i32 %x, 20
  br label %b21
b21:
  %a21 = add i32 %x, 21
  br label %b22
b22:
  %a22 = add i32 %x, 22
  br label %b23
b23:
  %a23 = add i32 %x, 23
  br label %b24
b24:
  %a24 = add i32 %x, 24
  br label %b25
b25:
  %a25 = add i32 %x, 25
  br label %b26
b26:
  %a26 = add i32 %x, 26
  br label %b27
b27:
  %a27 = add i32 %x, 27
  br label %b28
b28:
  %a28 = add i32 %x, 28
  br label %b29
b29:
  %a29 = add i32 %x, 29
  br label %b30
b30:
  %a30 = add i32 %x, 30
  br label %b31
b31:
  %a31 = add i32 %x, 31
  br label %b32
b32:
  %a32 = add i32 %x, 32
  br label %b33
b33:
  %a33 = add i32 %x, 33
  br label %b34
b34:
  %a34 = add i32 %x, 34
  br label %b35
b35:
  %a35 = add i32 %x, 35
  br label %b36
b36:
  %a36 = add i32 %x, 36
  br label %b37
b37:
  %a37 = add i32 %x, 37
  br label %b38
b38:
  %a38 = add i32 %x, 38
  br label %b39
b39:
  %a39 = add i32 %x, 39
  br label %b40
b40:
  %a40 = add i32 %x, 40
  br label %done
done:
  %r = call i32 @sink(i32 %x)
  ret i32 %r
}
