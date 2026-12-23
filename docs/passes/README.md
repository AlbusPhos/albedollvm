# Pass 文档

Albedollvm 当前提供以下 LLVM 树外 Pass，均通过 `-C passes=<短名或长名>` 启用：

| Pass | 短名 | 配置段 | 是否接入 `target_func` | 文档 |
|---|---|---|---|---|
| `RemoveLeak` | `rl` | `[remove_leak]` | 否 | [remove_leak.md](remove_leak.md) |
| `RustRemovePanic` | `rp` | `[rust_remove_panic]` | 是（规则键 `rust_remove_panic`；日志 `PASS_NAME = "RustRemovePanic"`） | [rust_remove_panic.md](rust_remove_panic.md) |
| `SliceObfuscation` | `so` | `[slice_obfuscation]` | 否（自有 `[[slice_obfuscation.rules]]`） | [slice_obfuscation.md](slice_obfuscation.md) |
| `ResolveDeclare` | `rd` | `[resolve_declare]` | 是（规则键 `resolve_declare`；日志 `PASS_NAME = "ResolveDeclare"`） | [resolve_declare.md](resolve_declare.md) |
| `BasicBlockSplit` | `bbs` | `[basic_block_split]` | 是（规则键 `basic_block_split`；日志 `PASS_NAME = "BasicBlockSplit"`） | [basic_block_split.md](basic_block_split.md) |
| `ControlFlowEntanglement` | `cfe` | `[control_flow_entanglement]` | 是（规则键 `control_flow_entanglement`；日志 `PASS_NAME = "ControlFlowEntanglement"`） | [control_flow_entanglement.md](control_flow_entanglement.md) |
| `ControlFlowFlattening` | `cff` | `[control_flow_flattening]` | 是（规则键 `control_flow_flattening`；日志 `PASS_NAME = "ControlFlowFlattening"`） | [control_flow_flattening.md](control_flow_flattening.md) |
| `AntiDisassembly` | `ad` | `[anti_disassembly]` | 是（规则键 `anti_disassembly`；日志 `PASS_NAME = "AntiDisassembly"`） | [anti_disassembly.md](anti_disassembly.md) |
| `MixedBooleanArithmetic` | `mba` | `[mixed_boolean_arithmetic]` | 是（规则键 `mixed_boolean_arithmetic`；日志 `PASS_NAME = "MixedBooleanArithmetic"`） | [mixed_boolean_arithmetic.md](mixed_boolean_arithmetic.md) |
| `AffineEncoding` | `ae` | `[affine_encoding]` | 是（规则键 `affine_encoding`；日志 `PASS_NAME = "AffineEncoding"`） | [affine_encoding.md](affine_encoding.md) |

命名约定：各 Pass 的 `ModulePass::name()` 与日志标签统一使用 PascalCase，配置段、`target_func` 规则键与 `-C passes` 长名统一使用 snake_case；短名（如 `rd`、`bbs`、`cfe`、`cff`、`ad`、`mba`、`ae`）保留为 CLI 别名。

> `bbs` 与 `cfe` 是正交的两段式流程：`bbs` 只做纯基本块切分并留下无条件 `br`，`cfe` 负责把这些（以及函数内原有的）无条件 `br` 改写为不透明谓词守卫的条件边。推荐组合顺序为 `-C passes=bbs,cfe`；单独运行 `bbs` 的切分边没有守卫，容易被后续优化合并或静态还原。

公共配置格式、查找顺序与 `[[target_func.rules]]` 语义见 [configuration.md](../configuration.md)；零导入完整流程见 [zero-import.md](../zero-import.md)。
