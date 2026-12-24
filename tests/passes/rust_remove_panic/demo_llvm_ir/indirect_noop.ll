; ModuleID = 'indirect_noop.ll'
source_filename = "indirect_noop.ll"

declare void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()

@panic_int = global i64 ptrtoint (ptr @_ZN4core9panicking9panic_fmt17h1234567890abcdefE to i64)
@panic_table = global [1 x ptr] [ptr @_ZN4core9panicking9panic_fmt17h1234567890abcdefE]

define void @naked_caller() #0 {
entry:
  call void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()
  ret void
}

attributes #0 = { naked }
