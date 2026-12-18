; ModuleID = 'indirect_only.ll'
source_filename = "indirect_only.ll"

declare void @_ZN4core9panicking9panic_fmt17h1234567890abcdefE()

@panic_ptr = global ptr @_ZN4core9panicking9panic_fmt17h1234567890abcdefE

define void @use_indirect() {
entry:
  ret void
}
