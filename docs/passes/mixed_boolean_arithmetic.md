# MixedBooleanArithmetic (`mba`)

纯 MBA（Mixed Boolean-Arithmetic）指令替换：把整数标量/整数向量（固定宽度 `<N x iM>` 与可扩展 `<vscale x N x iM>`）的 `add` / `sub` / `xor` / `and` / `or` 二元运算、`icmp eq` / `icmp ne` 比较与 `select` 替换为语义等价的混合布尔算术表达式；每个候选按概率抽样，再从该 opcode 的内部变体表中完全随机选择一种。向量运算保持按 lane 并行展开，不拆分为标量。

本 Pass 只做 MBA 等价改写，不引入常量分裂或噪音池。

函数选择复用 `target_func` 规则引擎（规则键 `mixed_boolean_arithmetic`）；未命中任何规则时按 `other_pct` 抽样。`-C passes` 长名为 `mixed_boolean_arithmetic`，短名为 `mba`。

## 配置

```toml
[mixed_boolean_arithmetic]
enabled = true
other_pct = 55
skip_total_insts = 20000
max_replaced_insts = 4096
inst_pct = 80
simd_enabled = true
poison_refinement_enabled = true
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `55` | 未命中 `target_func` 规则的函数参与替换的概率（`0..=100`，越界截断） |
| `skip_total_insts` | `usize` | `20000` | 函数原始指令总数超过该值时整函数跳过（安全阀）；`0` 表示跳过所有非空函数 |
| `max_replaced_insts` | `usize` | `4096` | 单函数最多成功替换的原始候选指令数（安全阀）；达到后剩余候选不再替换；`0` 修正为 `1` |
| `inst_pct` | `u8` | `80` | 候选二元/比较/`select` 指令被替换的概率（`0..=100`，越界截断）；一条向量指令按 1 个候选抽样，不按 lane 拆分 |
| `simd_enabled` | `bool` | `true` | 是否启用整数向量（SIMD）指令的 MBA 替换；关闭时仅处理标量整数 |
| `poison_refinement_enabled` | `bool` | `true` | 是否允许将带 `nsw` / `nuw` 的 `add` / `sub` 与带 `disjoint` 的 `or` 通过无 flag 包裹算术替换（合法 poison refinement）；关闭时跳过这些带标志指令 |

每个 opcode 的 MBA 变体在内部等概率随机选择，无权重配置：

- Add：`(A^B) + 2*(A&B)` 或 `(A|B) + (A&B)`（`2*(A&B)` 实现为 `(A&B)+(A&B)`，避免为向量构造 splat 常量）
- Sub：`(A^B) - 2*((~A)&B)` 或 `A + (-B)`（再在两个 Add MBA 变体中随机展开）
- Xor：`(A|B) - (A&B)` 或 `(A+B) - 2*(A&B)`
- And：`(A|B) - (A^B)` 或 `~(~A | ~B)`
- Or：`(A&B) + (A^B)` 或 `~(~A & ~B)`
- Select：`c ? A : B` → `B ^ ((A ^ B) & sext(c))`（`sext` 将 `i1` 掩码扩展到值位宽，向量与可扩展向量按 lane 并行）

## 与 `target_func` 的配合

- 规则键：`mixed_boolean_arithmetic`
- 显式包含：强制替换匹配函数（绕过 `other_pct`）；
- `exclude = true`：跳过匹配函数；
- 未命中规则（`Abstain`）：按 `other_pct` 抽样；
- 规则内可覆盖 `skip_total_insts`、`max_replaced_insts`、`inst_pct`、`simd_enabled`、`poison_refinement_enabled`；`enabled` 与 `other_pct` 只能放在全局 `[mixed_boolean_arithmetic]`。

```toml
[[target_func.rules]]
func = "sensitive_fn"
passes = { mixed_boolean_arithmetic = { inst_pct = 100, simd_enabled = true } }
exclude = false
```

## 变换语义

- **二元运算**：处理标量整数与整数向量（固定宽度及可扩展向量）的 `add/sub/xor/and/or`，元素类型必须为整数，覆盖全部整数位宽；`simd_enabled = false` 时整数向量全部跳过；同一 opcode 的 MBA 变体在内部等概率随机选择。
- **比较运算**：处理标量整数与整数向量上的 `icmp eq` / `icmp ne`，改写为 `(A ^ B) == 0` / `!= 0`；标量结果为 `i1`，固定向量结果为 `<N x i1>`，可扩展向量结果为 `<vscale x N x i1>`。
- **select**：处理条件为 `i1` 标量或 `i1` 元素向量、且两个分支为同型整数（标量/定长/可扩展向量）的 `select`，改写为 `B ^ ((A ^ B) & sext(c))`；条件与分支形状由原指令合法性保证。
- 替换后的指令保留原指令名；中间指令使用 `mba.*` 命名，便于日志与测试定位。
- 替换生成的 `freeze`、MBA 中间指令与最终结果继承原指令的 debug location（原指令无 `!dbg` 时不设置）。
- 候选在阶段开始时一次性收集，逐条在原指令之前构建等价表达式，随后 `RAUW` 并删除原指令；同一函数内后续候选重新读取操作数，正确处理前序替换带来的更新。
- 替换前仅跳过确定无 `undef`/`poison` 的叶子常量（`ConstantInt` / `ConstantFP` / `GlobalValue` / `ConstantPointerNull`）；其余所有操作数（运行期 SSA 值、`ConstantExpr`、派生 `undef`/`poison`、常量向量与聚合常量等，含字面 `undef`/`poison`）均对 `a`、`b` 各插入一次 `freeze`（`LLVMBuildFreeze` 支持标量、固定向量与可扩展向量），整个 MBA 展开图共享冻结后的 SSA 值，避免展开表达式对 `undef` 或其派生值进行多次独立求值。
- 默认 `poison_refinement_enabled = true` 时，带 `nsw` / `nuw` 的 `add` / `sub` 与带 `disjoint` 的 `or` 也会参与替换；新表达式使用无 flag 的包裹算术，属于合法的 LLVM 语义精化（将可能产生的 poison 精化为确定值）。关闭该开关时这些带标志指令保持原指令与标志。
- 纯 MBA 不引入额外全局量、噪音池或常量分裂逻辑；`ConstantInt` 等无 `undef`/`poison` 的叶子常量直接作为 MBA 表达式的普通操作数参与替换，常量向量 / 聚合常量等其余操作数在 `freeze` 后参与替换。

## 跳过的形态

- 声明函数、无基本块函数、指令数超过 `skip_total_insts` 的函数；
- 带 `naked` 属性的函数；
- 非整数类型（指针、浮点等）或非整数元素向量（浮点 / 指针向量），以及分支非整数的 `select`；
- `simd_enabled = false` 时的所有整数向量指令；
- `poison_refinement_enabled = false` 时带 `nsw` / `nuw` 的 `add` / `sub` 与带 `disjoint` 的 `or`（保持原指令与标志）；
- `icmp samesign` 比较（始终跳过，不受 `poison_refinement_enabled` 影响）；
- 除 `icmp eq` / `icmp ne` 以外的比较谓词；
- 未命中 `inst_pct` 随机抽样的候选指令；
- 达到 `max_replaced_insts` 成功替换上限后剩余未处理的候选指令。

## 管线与保留分析

在 `-C passes=mixed_boolean_arithmetic` / `-C passes=mba` 回调中挂载为 `ModulePass`，不追加额外原生清理 Pass。只要任一候选进入改写尝试（`touched` 标记，含最终替换数为 0、仅插入 `freeze` 或临时 MBA 指令的路径）或发生替换，就返回 `PreservedAnalyses::None`，否则返回 `PreservedAnalyses::All`。

## 日志与统计契约

- 禁用：`Pass 已在配置中禁用，跳过。`
- 函数完成：`函数 <name> 完成 MBA 指令替换: <N> 条二元/比较/select 运算`
- 函数未替换：`函数 <name> 未发生任何 MBA 指令替换`
- 汇总：`MBA 指令替换完成: <F> 个函数, <N> 条二元/比较/select 运算`
- 跳过原因（声明/基本块为空/指令超限/naked/概率未命中）均输出 `DEBUG` 日志。
