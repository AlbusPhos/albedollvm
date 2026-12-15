# InstructionSubstitute (`is`)

在 LLVM IR 阶段做两类混淆：

1. **MBA 指令替换**：把整数标量 `add` / `sub` / `xor` / `and` / `or` 二元运算与 `icmp eq` / `icmp ne` 比较替换为语义等价的混合布尔算术（MBA）表达式；每个候选按概率抽样，再从该 opcode 的变体表中按权重随机选择一种。
2. **常量分裂**：把指令中的 `ConstantInt` 操作数改写为与函数级共享噪音对组合的 opaque 表达式，避免常量以立即数形态直接出现在 IR 中。

函数选择复用 `target_func` 规则引擎（规则键 `instruction_substitute`）；未命中任何规则时按 `other_pct` 抽样。不再支持旧 C++ 实现的 `__OLLVM_PASS_OBFUSCATE_FORCE__` 内联汇编标记，需要强制目标时请使用 `target_func` 显式包含规则。

## 配置

```toml
[instruction_substitute]
enabled = true
other_pct = 32
max_total_insts = 20000
inst_pct = 60
const_pct = 35
min_bitwidth = 8

add_xorand_weight = 50
add_orand_weight = 50
sub_xorandnot_weight = 50
sub_vianeg_weight = 40
xor_orsuband_weight = 50
xor_addsuband_weight = 50
and_orsubxor_weight = 50
and_demorgan_weight = 50
or_andaddxor_weight = 50
or_demorgan_weight = 50
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `32` | 未命中 `target_func` 规则的函数参与替换的概率（`0..=100`，越界截断） |
| `max_total_insts` | `usize` | `20000` | 单函数初始指令总数上限，超过则整函数跳过；`0` 修正为 `1` |
| `inst_pct` | `u8` | `60` | 候选二元/比较指令被替换的概率（`0..=100`） |
| `const_pct` | `u8` | `35` | 候选常量操作数被分裂的概率（`0..=100`） |
| `min_bitwidth` | `usize` | `8` | 参与替换的最小整数位宽；下限 `2` |
| `add_xorand_weight` | `u32` | `50` | Add 变体 `(A^B) + ((A&B)<<1)` 权重 |
| `add_orand_weight` | `u32` | `50` | Add 变体 `(A\|B) + (A&B)` 权重 |
| `sub_xorandnot_weight` | `u32` | `50` | Sub 变体 `(A^B) - ((~A&B)<<1)` 权重 |
| `sub_vianeg_weight` | `u32` | `40` | Sub 变体 `A + (-B)`（再走 AddXorAnd）权重 |
| `xor_orsuband_weight` | `u32` | `50` | Xor 变体 `(A\|B) - (A&B)` 权重 |
| `xor_addsuband_weight` | `u32` | `50` | Xor 变体 `(A+B) - ((A&B)<<1)` 权重 |
| `and_orsubxor_weight` | `u32` | `50` | And 变体 `(A\|B) - (A^B)` 权重 |
| `and_demorgan_weight` | `u32` | `50` | And 变体 `~(~A \| ~B)` 权重 |
| `or_andaddxor_weight` | `u32` | `50` | Or 变体 `(A&B) + (A^B)` 权重 |
| `or_demorgan_weight` | `u32` | `50` | Or 变体 `~(~A & ~B)` 权重 |

权重为 `0` 表示禁用该变体；同一 opcode 的变体权重总和为 `0` 时回退为等概率随机选择。

旧 C++ 环境变量与配置字段的对应关系：

| 旧环境变量 | 新配置字段 |
|---|---|
| `IS_MAX_TOTAL_INSTS` | `max_total_insts` |
| `IS_OBF_PROB` | `other_pct` |
| `IS_INST_PROB` | `inst_pct` |
| `IS_CONST_PROB` | `const_pct` |
| `IS_MIN_BITWIDTH` | `min_bitwidth` |
| `IS_ADD_XORAND_W` 等 | 对应 `*_weight` 字段 |

## 与 `target_func` 的配合

- 规则键：`instruction_substitute`
- 显式包含：强制替换匹配函数（绕过 `other_pct`）；
- `exclude = true`：跳过匹配函数；
- 未命中规则（`Abstain`）：按 `other_pct` 抽样；
- 规则内可覆盖 `max_total_insts`、`inst_pct`、`const_pct`、`min_bitwidth` 与全部权重字段；`enabled` 与 `other_pct` 只能放在全局 `[instruction_substitute]`。

```toml
[[target_func.rules]]
func = "sensitive_fn"
passes = { instruction_substitute = { inst_pct = 100, const_pct = 100 } }
exclude = false
```

## 变换语义

- **二元运算**：只处理标量整数类型（排除向量与指针）且位宽不小于 `min_bitwidth` 的 `add/sub/xor/and/or`。
- **比较运算**：只处理标量整数上的 `icmp eq` / `icmp ne`，改写为 `(A ^ B) == 0` / `!= 0`。
- 替换后的指令保留原指令名；中间指令使用 `is.*` 命名，便于日志与测试定位。
- 候选在阶段开始时一次性收集，逐条在原指令之前构建等价表达式，随后 `RAUW` 并删除原指令；同一函数内后续候选重新读取操作数，正确处理前序替换带来的更新。
- **常量分裂**：在二元替换之后扫描指令直接操作数中的 `ConstantInt`，仅处理位宽 `min_bitwidth..=64` 且通过安全门控的常量；新表达式均为 `C ^ N1 ^ N2` 或 `C + N1 - N2`，其中 `N1/N2` 来自模块级 `internal` `i64` 全局量 `__is_noise_pool`（随机初值、8 字节对齐）的两次不同 `volatile load`，再按目标位宽截断。
- **函数级共享噪音对**：每个发生常量分裂的函数只在入口块（首条非 PHI/调试/静态 alloca 指令之前）插入一次 `N1/N2` 两条 `volatile` load，并在函数内所有常量分裂点复用（按位宽缓存截断结果）。两次独立 `volatile` load 不能合并为同一个 SSA 值，否则 `x ^ x` 会被优化器折叠；它们保证运行期 `N1 == N2` 从而使 `C ^ N1 ^ N2` / `C + N1 - N2` 等价于 `C`。
- 仅在确实存在常量分裂目标时才懒创建 `__is_noise_pool`；若模块已存在同名全局量且类型不是 `i64`，记录错误并跳过常量分裂。
- 常量分裂的插入点：普通指令之前；PHI 的入边常量下沉到对应前驱基本块的终结符之前。
- 只处理从入口可达的基本块/入边，保证入口块定义的噪音对支配全部使用点。

## 跳过的形态

- 声明函数、无基本块函数、指令数超过 `max_total_insts` 的函数；
- 带 `naked` 属性的函数；
- 常量操作数所在使用者为以下情形时跳过该操作数：
  - `switch`、`alloca`、`landingpad`、`catchpad`、`cleanuppad`、`catchswitch`、`catchret`、`cleanupret`、`indirectbr`；
  - GEP 的结构体字段索引（数组索引仍可分裂）；
  - 内联汇编调用、`musttail` 调用、operand bundle 输入、callee 操作数、非实参操作数；
  - 内建函数（intrinsic）调用的实参、带 `immarg` 属性的参数；
  - 入口块首条非 PHI 指令为不可插入 EH pad（`landingpad` / `catchpad` / `cleanuppad` / `catchswitch`）时，整函数跳过常量分裂（二元替换仍可进行）；
  - PHI 入边来自不可达前驱或前驱终结符不可插桩时跳过该常量；
  - 插入点会落在紧邻 `musttail call` 的 `ret` 之前（切断 musttail 相邻约束）时跳过该常量。

## 管线与保留分析

在 `-C passes=is` / `-C passes=instruction_substitute` 回调中挂载为 `ModulePass`，不追加额外原生清理 Pass。任意函数发生替换时返回 `PreservedAnalyses::None`，否则返回 `All`。

## 日志与统计契约

- 禁用：`Pass 已在配置中禁用，跳过。`
- 函数完成：`函数 <name> 完成指令替换: <N> 条二元/比较运算, <M> 个常量`
- 汇总：`指令替换完成: <F> 个函数, <N> 条二元/比较运算, <M> 个常量`
- 跳过原因（声明/基本块为空/指令超限/naked/概率未命中）均输出 `DEBUG` 日志。
