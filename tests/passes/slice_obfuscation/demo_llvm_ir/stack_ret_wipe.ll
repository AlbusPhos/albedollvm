; ModuleID = 'stack_ret_wipe.ll'
source_filename = "stack_ret_wipe.ll"

@secret_branch = internal constant [16 x i8] c"sk-live-branch0\00", align 1
@secret_gep = internal constant [16 x i8] c"sk-live-gep0000\00", align 1

define i8 @branch_read(i1 %c) {
entry:
  br i1 %c, label %left, label %right

left:
  %a = load i8, ptr @secret_branch, align 1
  ret i8 %a

right:
  %b = load i8, ptr @secret_branch, align 1
  ret i8 %b
}

define i8 @gep_read(i64 %idx) {
entry:
  %p = getelementptr inbounds i8, ptr @secret_gep, i64 %idx
  %v = load i8, ptr %p, align 1
  ret i8 %v
}
