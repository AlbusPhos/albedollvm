# Pass 文档

Albedollvm 当前提供以下 LLVM 树外 Pass，均通过 `-C passes=<短名或长名>` 启用：

| Pass | 短名 | 配置段 | 是否接入 `target_func` | 文档 |
|---|---|---|---|---|
| `RemoveLeak` | `rl` | `[remove_leak]` | 否 | [remove_leak.md](remove_leak.md) |
| `RustRemovePanic` | `rp` | `[rust_remove_panic]` | 否 | [rust_remove_panic.md](rust_remove_panic.md) |
| `SliceObfuscation` | `so` | `[slice_obfuscation]` | 否（自有 `[[slice_obfuscation.rules]]`） | [slice_obfuscation.md](slice_obfuscation.md) |
| `ResolveDeclare` | `rd` | `[resolve_declare]` | 是（`PASS_NAME = "resolve_declare"`） | [resolve_declare.md](resolve_declare.md) |
| `BasicBlockSplit` | `bbs` | `[basic_block_split]` | 是（`PASS_NAME = "BasicBlockSplit"`） | [basic_block_split.md](basic_block_split.md) |

公共配置格式、查找顺序与 `[[target_func.rules]]` 语义见 [configuration.md](../configuration.md)；零导入完整流程见 [zero-import.md](../zero-import.md)。
