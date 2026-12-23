# AffineEncoding (`ae`)

模 `2^n` 仿射编码运算替换：为选中的标量整数值分配随机奇数乘数与偏移

$$
E_K(x) = a x + b \pmod{2^n},\qquad K=(a,b)
$$

其中 $a$ 为奇数，存在模逆 $a^{-1}$。Pass 在编码域内完成封闭运算，在不支持的操作和观测边界处插入解码；可编码的 PHI 统一密钥并在入边重编码，其余 PHI 保持明文语义。

函数选择复用 `target_func` 规则引擎（规则键 `affine_encoding`）；未命中任何规则时按 `other_pct` 抽样。`-C passes` 长名为 `affine_encoding`，短名为 `ae`。

## 配置

```toml
[affine_encoding]
enabled = true
other_pct = 55
skip_total_insts = 20000
max_replaced_insts = 4096
encode_pct = 90
rekey_pct = 75
poison_refinement_enabled = false
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `55` | 未命中 `target_func` 规则的函数参与编码的概率（`0..=100`，越界截断） |
| `skip_total_insts` | `usize` | `20000` | 函数原始指令总数超过该值时整函数跳过（安全阀）；`0` 表示跳过所有非空函数 |
| `max_replaced_insts` | `usize` | `4096` | 单函数最大指令替换数（最多替换的非 `icmp eq/ne` 原始指令数，`icmp` 不计入该预算）；达到后其余指令按边界解码处理（`icmp eq/ne` 仍可在已编码操作数上做编码域比较改写）；`0` 修正为 `1` |
| `encode_pct` | `u8` | `90` | 候选指令进入编码域的概率（`0..=100`，越界截断） |
| `rekey_pct` | `u8` | `75` | 新密钥生成概率（`0..=100`，越界截断）；未命中时优先继承首个已编码操作数的密钥 |
| `poison_refinement_enabled` | `bool` | `false` | 是否允许合法的 poison refinement：丢弃 `nsw` / `nuw` 改写带标志的 `add` / `sub` / `mul` / `shl` / `trunc`，并允许 `samesign` 的 `icmp eq/ne`（改写时清除 `samesign` 标志） |

全局配置与规则覆盖配置均启用 `deny_unknown_fields`，未列出的字段会导致解析失败。

## 与 `target_func` 的配合

- 规则键：`affine_encoding`
- 显式包含：强制编码匹配函数（绕过 `other_pct`）；
- `exclude = true`：跳过匹配函数；
- 未命中规则（`Abstain`）：按 `other_pct` 抽样；
- 规则内可覆盖 `skip_total_insts`、`max_replaced_insts`、`encode_pct`、`rekey_pct`、`poison_refinement_enabled`；`enabled` 与 `other_pct` 只能放在全局 `[affine_encoding]`。

```toml
[[target_func.rules]]
func = "sensitive_fn"
passes = { affine_encoding = { encode_pct = 100, rekey_pct = 100 } }
exclude = false
```

## 编码域公式

对输入密钥 $K_i=(a_i,b_i)$、输出密钥 $K_o=(a_o,b_o)$，令 $p_i=a_o a_i^{-1}$、$q=a_o a_1^{-1}a_2^{-1}$：

| 运算 | 编码域改写 |
|---|---|
| 常量/编码/解码 | $E_{K_o}(c)=a_o c+b_o$；$D_{K_i}(u_i)=a_i^{-1}(u_i-b_i)$ |
| 重编码 $K_i \to K_o$ | $p_i u_i + (b_o-p_i b_i)$ |
| 加法 | $p_1 u_1+p_2 u_2+(b_o-p_1 b_1-p_2 b_2)$ |
| 减法 | $p_1 u_1-p_2 u_2+(b_o-p_1 b_1+p_2 b_2)$ |
| 乘常量 $c$ | $p_c u_1+(b_o-p_c b_1)$，$p_c=a_o c a_1^{-1}$ |
| 一般乘法 | $q(u_1-b_1)(u_2-b_2)+b_o$ |
| 按位取反 `xor x, -1` | $-p_1 u_1+(p_1 b_1+b_o-a_o)$ |
| 常量左移 `shl x, c` | 当 $c<n$ 时等价于乘 $2^c$，套用乘常量公式 |
| `icmp eq/ne` | 同一密钥直接比较；常量替换为 $E_K(c)$；结果保持明文 `i1` |
| `select` | 条件保持明文，两个数据分支重编码到输出密钥后执行 `select` |
| `trunc` | 目标密钥取源密钥低位兼容值 $a_m=a_n\bmod 2^m$、$b_m=b_n\bmod 2^m$，直接截断已编码值 |
| `phi` | 可编码的 PHI 分配统一密钥：常量入边替换为编码常量，变量入边在前驱一侧重编码到该密钥；循环 PHI 先统一分配密钥再单遍修正入边（等价于不动点）。不可编码的 PHI（边界块内、入边来自 `catchswitch`、值来自不透明块或是终结符结果等）保持明文，编码值在入边解码 |

所有系数与编码常量在编译期折叠；中间指令使用 `ae.*` 命名，被替换的原始指令保留原名。被替换生成的编码结果指令在自身没有 `!dbg` 时继承原指令的 debug location；原地改写（`select` / `trunc` / `icmp` 等）与操作数替换保留原指令已有的 `!dbg`。重编码结果若与已有编码 SSA 值位型相同但密钥不同，会复制出独立 SSA 值（`freeze`）并绑定新密钥，不覆盖原有密钥映射与解码缓存。

## 跳过的形态

- 声明函数、无基本块函数、指令数超过 `skip_total_insts` 的函数；
- 含 `naked` / `returns_twice` 属性或 `rust_eh_personality` 的函数；
- 位宽不在 `2..=128` 的标量整数指令（`i128` 的密钥与模逆使用 `u128` 计算）；
- 指针、浮点、可缩放向量与 `i1` 值（`i1` 比较结果保持明文）；
- 带 `nsw` / `nuw` 标志的加减乘、移位与 `trunc` 指令（`poison_refinement_enabled = false` 时保持原指令并按边界解码操作数；`trunc` 若保留原有标志作用在编码操作数上会错误引入 poison）；
- 带 `samesign` 标志的 `icmp`（`poison_refinement_enabled = false` 或非 `eq/ne` 时保持原指令与标志，按边界解码操作数，避免编码改变符号位后产生错误 poison）；
- 未命中 `encode_pct` 抽样的可编码运算/转换候选，或达到 `max_replaced_insts` 后的非 `icmp eq/ne` 指令（`icmp eq/ne` 只要存在已编码操作数仍按编码域比较改写）。

## 块级门控

函数内的块按形态分类：普通块正常建立编码域；下列块只做边界解码（把已编码操作数解码回明文），不在其中建立新的编码域：

- EH pad 块（含 `landingpad`）与 token 块（`catchpad` / `cleanuppad` / `catchswitch` 等 WinEH funclet）：永不往 pad 指令之前插入指令，也不把块内的值带入编码域；
- `musttail` 调用块与含受限终结符（`invoke` / `resume` / `catchret` / `cleanupret` / `indirectbr` / `callbr`）的块：`invoke` 的普通参数照常解码，unwind 边不变；永不插到 `musttail` 与 `ret` 之间；
- 含 operand bundle 指令的块；
- 不可达块：只做边界解码，不改写其中的非 PHI 指令。

边界块中定义的值只有在紧跟定义、且插入点不在 pad 指令之前时才可被其它块带入编码域；PHI 入边仍由 `fix_phi_incoming` 统一解码。

## 向量

定长整数向量（`<N x iT>`）与标量共用同一套公式：同一仿射密钥逐 lane 作用，`add` / `sub` / `mul` / `not` / 常量 `shl` / `trunc` / `select` 均按 lane 封闭。常量操作数必须能表示为 splat（全部 lane 相同），否则按边界解码；向量 `icmp eq/ne` 输出 `<N x i1>` 保持明文；`select` 的条件可以是标量 `i1` 或与数据同 lane 数的 `<N x i1>`。

## Poison refinement

`poison_refinement_enabled = true` 时允许两类合法精化（新语义是原语义的子集，只会把原程序的 poison 精化为确定值，不会引入新 poison）：

- 丢弃 `nsw` / `nuw`：带标志的 `add` / `sub` / `mul` / `shl` 被整体替换为无标志的编码域运算；`trunc` 在编码成功并确定改写后清除 `nsw` / `nuw`，编码失败时保留原标志。原指令溢出时产生 poison，新指令给出确定值，属于精化。
- `samesign` 的 `icmp eq/ne`：编码是双射，`eq/ne` 结果不变；但 `samesign` 的 poison 条件依赖明文符号位，编码后符号位改变，因此改写时必须清除 `samesign`（清除后只会在原程序已 poison 时给出确定值）。

## 边界与不支持操作

以下操作不满足模 `2^n` 仿射封闭性，Pass 会在其操作数上插入解码，结果保持明文；若结果后续用于编码指令，再按需插入编码：

- `and` / `or` / `xor`（除 `xor x, -1` 取反外）；
- 变量移位、`lshr` / `ashr`、除法 / 取余；
- `icmp` 大小比较（`ult/slt/...`）；
- `zext` / `sext`、`freeze`、指针相关转换；
- 普通调用、`load` / `store`、原子操作、内联汇编与 intrinsic、`switch` 条件等按边界解码操作数；`invoke` 的普通参数同样按边界解码，unwind 边保持原样。

## 管线与保留分析

在 `-C passes=affine_encoding` / `-C passes=ae` 回调中挂载为 `ModulePass`，不追加额外原生清理 Pass。可使用 `-C passes=mba,ae` 等组合与 `MixedBooleanArithmetic` 叠加。任意函数发生指令改写或转换插入时返回 `PreservedAnalyses::None`，否则返回 `PreservedAnalyses::All`。

## 日志与统计契约

- 禁用：`Pass 已在配置中禁用，跳过。`
- 函数完成：`函数 <name> 完成仿射编码: <N> 条指令进入编码域`
- 函数未编码：`函数 <name> 未发生仿射编码`
- 汇总：`仿射编码完成: <F> 个函数, <N> 条指令进入编码域`
- 跳过原因（声明/空函数/属性/EH/指令超限/概率未命中）均输出 `DEBUG` 日志。
