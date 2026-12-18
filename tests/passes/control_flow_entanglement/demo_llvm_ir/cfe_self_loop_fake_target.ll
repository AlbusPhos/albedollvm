; ModuleID = 'cfe_self_loop_and_fake_target.ll'
source_filename = "cfe_self_loop_and_fake_target.ll"

define void @self_loop(i1 %c) {
entry:
  br i1 %c, label %loop, label %exit
loop:
  br label %loop
exit:
  ret void
}

define i32 @fake_target(i32 %x) {
entry:
  br label %__llvm_cfe_blk_preexisting_0
__llvm_cfe_blk_preexisting_0:
  ret i32 %x
}
