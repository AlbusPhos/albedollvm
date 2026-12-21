source_filename = "i128.ll"

@key = internal constant [2 x i128] [i128 123456789012345678901234567890, i128 -987654321098765432109876543210], align 16

define i128 @load_key() {
entry:
  %v = load i128, ptr @key, align 16
  ret i128 %v
}
