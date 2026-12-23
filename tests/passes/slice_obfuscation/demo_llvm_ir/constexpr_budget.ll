source_filename = "constexpr_budget.ll"

; 右侧链按共享 32 节点预算校准：左侧短链可物化，右侧在看到 @g 之前耗尽旧预算。
; 内层 add 1 只为阻止 inttoptr(ptrtoint) 被常量折叠，父指令仍是引用两侧 @g 的 add。
; 修复后要么两侧都物化且不再引用这条 constexpr，要么整条 add 保持原样。


@g = internal constant [25 x i8] c"sk-live-0123456789abcdef\00", align 1

define i64 @use_budget() {
entry:
  ret i64 add (i64 ptrtoint (ptr getelementptr inbounds ([25 x i8], ptr @g, i64 0, i64 1) to i64), i64 ptrtoint (ptr getelementptr inbounds ([25 x i8], ptr inttoptr (i64 add (i64 ptrtoint (ptr getelementptr inbounds ([25 x i8], ptr inttoptr (i64 add (i64 ptrtoint (ptr getelementptr inbounds ([25 x i8], ptr inttoptr (i64 add (i64 ptrtoint (ptr getelementptr inbounds ([25 x i8], ptr inttoptr (i64 add (i64 ptrtoint (ptr getelementptr inbounds ([25 x i8], ptr inttoptr (i64 add (i64 ptrtoint (ptr getelementptr inbounds ([25 x i8], ptr inttoptr (i64 add (i64 ptrtoint (ptr getelementptr inbounds ([25 x i8], ptr @g, i64 0, i64 1) to i64), i64 1) to ptr), i64 0, i64 1) to i64), i64 1) to ptr), i64 0, i64 1) to i64), i64 1) to ptr), i64 0, i64 1) to i64), i64 1) to ptr), i64 0, i64 1) to i64), i64 1) to ptr), i64 0, i64 1) to i64), i64 1) to ptr), i64 0, i64 1) to i64))
}
