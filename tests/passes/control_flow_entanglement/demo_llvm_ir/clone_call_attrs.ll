source_filename = "clone_call_attrs.ll"

declare swiftcc void @callee_swift(ptr swifterror)

define void @caller_swift() {
entry:
  %err = alloca swifterror ptr, align 8
  br label %call
call:
  call swiftcc void @callee_swift(ptr swifterror %err)
  ret void
}
