source_filename = "unreachable_block.ll"

; dead_intra: 不可达的孤立块应先删除再平坦化。
define i32 @dead_intra(i32 %x) {
entry:
  %c = icmp sgt i32 %x, 0
  br i1 %c, label %pos, label %neg
pos:
  ret i32 %x
neg:
  ret i32 0
dead:
  %u = add i32 %v, 1
  %v = add i32 %x, 2
  ret i32 %u
}

; dead_to_phi: 可达 PHI 持有来自不可达前驱的入边，删除死块时需重建 PHI。
define i32 @dead_to_phi(i32 %x) {
entry:
  br label %join
dead:
  %d = add i32 %x, 5
  br label %join
join:
  %p = phi i32 [ %x, %entry ], [ %d, %dead ]
  ret i32 %p
}

; dead_addr: 不可达块的地址被 blockaddress 取用，必须整函数跳过。
define i32 @dead_addr(i32 %x) {
entry:
  br label %pos
pos:
  ret i32 %x
dead:
  %u = add i32 %x, 1
  ret i32 %u
}

@ba = global ptr blockaddress(@dead_addr, %dead)
