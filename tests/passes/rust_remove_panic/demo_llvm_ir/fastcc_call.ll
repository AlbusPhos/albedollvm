source_filename = "fastcc_call.ll"

declare fastcc void @_ZN4core9panicking5panic17h1234567890abcdefE(ptr)

define void @caller(ptr %msg) {
entry:
  call fastcc void @_ZN4core9panicking5panic17h1234567890abcdefE(ptr %msg)
  unreachable
}
