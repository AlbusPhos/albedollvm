source_filename = "middle_terminators.ll"
target triple = "x86_64-unknown-linux-gnu"

define void @indirectbr_middle(ptr %addr) {
entry:
  br label %dispatch
dispatch:
  indirectbr ptr %addr, [label %a, label %b]
a:
  ret void
b:
  ret void
}

define void @callbr_middle() {
entry:
  br label %dispatch
dispatch:
  callbr void asm sideeffect "nop", "!i"()
          to label %fallthrough [label %alternate]
fallthrough:
  ret void
alternate:
  ret void
}
