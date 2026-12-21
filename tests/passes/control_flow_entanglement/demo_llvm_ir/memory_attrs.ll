source_filename = "memory_attrs.ll"

define i32 @fn_readnone(i32 %x) readnone {
entry:
  br label %next
next:
  ret i32 %x
}

define i32 @fn_memory_none(i32 %x) memory(none) {
entry:
  br label %next
next:
  ret i32 %x
}
