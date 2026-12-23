source_filename = "entry_indirectbr.ll"
target triple = "x86_64-unknown-linux-gnu"

define void @entry_indirectbr(ptr %addr) {
entry:
  indirectbr ptr %addr, [label %a, label %b]
a:
  ret void
b:
  ret void
}
