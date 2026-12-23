source_filename = "lazy_align_deep.ll"

@arr = internal constant [16 x i8] c"sk-live-0123456\00", align 1

declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg)
declare void @llvm.memset.p0.i64(ptr nocapture writeonly, i8, i64, i1 immarg)

define i8 @deep_gep_chain(i64 %i) {
entry:
  %p0 = getelementptr inbounds i8, ptr @arr, i64 %i
  %p1 = getelementptr inbounds i8, ptr %p0, i64 %i
  %p2 = getelementptr inbounds i8, ptr %p1, i64 %i
  %p3 = getelementptr inbounds i8, ptr %p2, i64 %i
  %p4 = getelementptr inbounds i8, ptr %p3, i64 %i
  %p5 = getelementptr inbounds i8, ptr %p4, i64 %i
  %p6 = getelementptr inbounds i8, ptr %p5, i64 %i
  %p7 = getelementptr inbounds i8, ptr %p6, i64 %i
  %p8 = getelementptr inbounds i8, ptr %p7, i64 %i
  %p9 = getelementptr inbounds i8, ptr %p8, i64 %i
  %v = load i8, ptr %p9, align 16
  ret i8 %v
}

define i8 @deep_mixed_chain(i1 %c, i64 %i) {
entry:
  %g0 = getelementptr inbounds i8, ptr @arr, i64 %i
  %s0 = select i1 %c, ptr %g0, ptr @arr
  %g1 = getelementptr inbounds i8, ptr %s0, i64 %i
  %s1 = select i1 %c, ptr %g1, ptr %g0
  %g2 = getelementptr inbounds i8, ptr %s1, i64 %i
  %s2 = select i1 %c, ptr %g2, ptr %g1
  %g3 = getelementptr inbounds i8, ptr %s2, i64 %i
  %s3 = select i1 %c, ptr %g3, ptr %g2
  %g4 = getelementptr inbounds i8, ptr %s3, i64 %i
  %s4 = select i1 %c, ptr %g4, ptr %g3
  %g5 = getelementptr inbounds i8, ptr %s4, i64 %i
  br i1 %c, label %left, label %right
left:
  %pl = getelementptr inbounds i8, ptr %g5, i64 1
  br label %merge
right:
  %pr = getelementptr inbounds i8, ptr %g5, i64 2
  br label %merge
merge:
  %phi = phi ptr [ %pl, %left ], [ %pr, %right ]
  %v = load i8, ptr %phi, align 16
  ret i8 %v
}

define void @mem_and_atomic_ops() {
entry:
  call void @llvm.memcpy.p0.p0.i64(ptr align 16 @arr, ptr align 16 @arr, i64 4, i1 false)
  call void @llvm.memset.p0.i64(ptr align 16 @arr, i8 0, i64 4, i1 false)
  %old = atomicrmw add ptr @arr, i8 1 monotonic, align 16
  %pair = cmpxchg ptr @arr, i8 0, i8 1 monotonic monotonic, align 16
  ret void
}
