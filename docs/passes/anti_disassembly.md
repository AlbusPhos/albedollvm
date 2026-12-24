# AntiDisassembly (`ad`)

通过 [`anti-disassembly`](https://crates.io/crates/anti-disassembly) 过程宏编译反反汇编内联汇编模板函数，并在选定函数的入口块及可选中间基本块中注入对模板函数的调用；随后由原生 LLVM `AlwaysInlinerPass` 将模板内联到调用点，再由 `GlobalDCEPass` 清理已无引用的 internal 模板函数。

> [!IMPORTANT]
> 本 Pass 支持 `x86_64`、`x86` 与 `aarch64` 目标架构：`arm64-*` 三元组别名映射为 `aarch64`，`x86_64h-*` 映射为 `x86_64`；`aarch64_be-*`（大端）、`arm64e-*`（PAC ABI）与 `arm64_32-*`（ILP32）因字节序 / ABI 未验证而保持拒绝。其他架构会记录警告并跳过，不修改 IR。

## 效果展示

以下截图来自 IDA 对注入后的 `x86_64` 示例程序（`demo_cargo` 的 `demo`）的分析结果。

### 反汇编视图

![AntiDisassembly 反汇编视图](../../assets/passes/anti_disassembly/ida-disassembly.png)

`main` 过程被入口注入的内联汇编提前截断，IDA 出现 `main endp; sp-analysis failed`；其后出现花指令字节、伪函数块与重叠指令，反汇编结果被扰乱。

### 函数入口花指令

![AntiDisassembly 入口花指令](../../assets/passes/anti_disassembly/entry-gadget.png)

入口区域的 `push` / `add [rsp+...]` / `retn` gadget 片段；gadget 执行后会回到正常控制流，但静态反汇编会将其后的字节误识别为新的指令或垃圾代码。


## 配置

```toml
[anti_disassembly]
enabled = true
other_pct = 55
insert_count_max = 5
insert_pct = 50
asm_count = 2
asm_garbage = 12
entry_required = true
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `55` | 未命中 `target_func` 规则的函数参与注入的概率（`0..=100`，越界截断） |
| `insert_count_max` | `usize` | `5` | 入口之外的额外中间注入点上限（不含入口注入）；`0` 表示不追加中间注入点，允许范围 `0..=128`，越界截断 |
| `insert_pct` | `u8` | `50` | 已选中的函数追加中间注入点的概率（`0..=100`，越界截断）；仅 `insert_count_max > 0` 时生效 |
| `asm_count` | `u8` | `2` | 传给 `anti_disassembly!(count = ...)` 的每个注入点 gadget 数量，允许范围 `1..=8` |
| `asm_garbage` | `u8` | `12` | 传给 `anti_disassembly!(garbage = ...)` 的垃圾字节基准大小，允许范围 `1..=64` |
| `entry_required` | `bool` | `true` | 入口块不满足注入条件时是否跳过整函数；`false` 时记录“无入口保护”并继续尝试中间注入点；仅属于全局配置，不能在规则内覆盖 |

`red-zone-safety` 是临时模板工程的固定编译特性，不能通过配置关闭（在 `x86_64` 目标上保护 red zone，对其他架构无影响）。


## 与 `target_func` 的配合

- 规则键：`anti_disassembly`
- 显式包含：强制为匹配函数启用注入；入口块满足安全条件时执行入口注入，否则按 `entry_required` 跳过或仅尝试中间注入；
- `exclude = true`：跳过匹配函数；
- 未命中规则（`Abstain`）：按 `other_pct` 抽样；命中抽样后同样按入口安全条件与 `entry_required` 处理；
- 规则内可覆盖 `insert_count_max`、`insert_pct`、`asm_count`、`asm_garbage`；`enabled`、`other_pct` 与 `entry_required` 只能放在全局 `[anti_disassembly]`。

内联表示例：

```toml
[[target_func.rules]]
func = "sensitive_fn"
passes = {
    anti_disassembly = {
        insert_count_max = 2,
        insert_pct = 100,
        asm_count = 1,
        asm_garbage = 12,
    },
}
```

子表写法（自动挂载到最近一条 `[[target_func.rules]]`）：

```toml
[[target_func.rules]]
func = "sensitive_fn"

[target_func.rules.passes.anti_disassembly]
insert_count_max = 1
insert_pct = 50
asm_count = 2
asm_garbage = 16
```

## 注入与门控语义

- 只处理函数定义，跳过声明函数；
- 跳过带 `naked`、`returns_twice` 属性的函数；
- **入口注入**：函数被选中（规则显式包含或 `other_pct` 抽样命中）后，先检查入口块是否满足安全条件；
  - 满足时无条件在入口块开头（首个非 PHI、非前导 `alloca` 指令之前）插入一个模板调用；
  - 不满足时默认（`entry_required = true`）跳过整函数并记录告警；配置 `entry_required = false` 时记录“无入口保护”并继续尝试中间注入点；
- **额外中间注入点**：仅当 `insert_count_max > 0` 且按 `insert_pct` 概率命中时，从除入口块外的安全基本块中均匀随机抽取至多 `insert_count_max` 个；插入位置优先于块内 `musttail` 调用之前（保持其紧邻 `ret`），否则为终结符之前；`landingpad` 块（插在其后）以及 `indirectbr` / `callbr` 终结符之前均允许插入；
- 允许以 `invoke` 终结的块参与入口与中间注入（插入点位于 `invoke` 之前）；模板函数与插入调用均显式标记 `nounwind`，不改变异常边；
- `musttail` 调用：入口注入可正常进行（位于 `musttail call` 之前）；中间注入插入到 `musttail call` 之前而不是其与 `ret` 之间；
- WinEH funclet 内的普通块允许注入：调用通过 funclet pad 自动附带 `"funclet"` operand bundle，避免在 funclet 中插入裸调用导致 IR 非法；含 token 型指令（结果或操作数，如 catchpad / cleanuppad 本身）的块仍跳过；
- 入口块跳过含 `landingpad` 的块；入口块跳过以 `catchswitch` / `cleanupret` / `catchret` / `resume` / `indirectbr` / `callbr` 终结的块，中间块仅跳过前四类；
- 模板按 `(asm_count, asm_garbage)` 池化复用（模块级最多 16 份），相同规格的注入点共享同一份随机汇编模板，避免每站点独立编译临时函数；模板编译按目标三元组传入 `arch = "x86" | "x86_64" | "aarch64"`；
- 注入前校验模块目标架构与 rs2ir 实际编译目标（`OLLVM_TEST_TARGET` 优先于 `[rust_toolchain].target`，缺省为宿主）一致，且生成的模板 IR 必须包含内联汇编（解析 IR 后结构化检查是否存在 `InlineAsm` 被调值，而不是依赖文本片段）；不一致或模板为空时报错并跳过注入，不修改 IR；
- 模板函数链接后设为 `internal`，清除 `noinline` 并显式设置 `alwaysinline` 与 `nounwind`，同时移除临时函数自带的 `target-cpu` / `target-features` / `tune-cpu` 字符串属性，避免与宿主函数的属性不兼容导致 `AlwaysInliner` 拒绝内联；
- 当前验证范围为 x86 / x86_64 / AArch64；Windows GNU x86_64 交叉编译可用，Windows MSVC 与 Windows ARM64 未验证。交叉编译步骤见 [Windows 交叉编译指南](../cross-compile-windows.md)。

## 原生管线

在 `-C passes=ad` / `-C passes=anti_disassembly` 回调中按顺序追加：

```text
AntiDisassemblyPass
  → AlwaysInlinerPass
  → GlobalDCEPass
```

`AlwaysInlinerPass` 内联模板函数并保留内联汇编的 `sideeffect`、`alignstack`、`inteldialect`（`x86` / `x86_64`）与约束字符串；`GlobalDCEPass` 清理已无引用的 internal 模板函数。测试或调试时可通过 `-C passes=ad,verify` 追加 LLVM verifier。

## 限制与注意事项

- 支持 `x86` / `x86_64` / `aarch64` 目标架构，RISC-V、ARM32 等其他架构会跳过；
- `anti_disassembly!` 会真实执行栈操作与内联汇编，固定使用 `red-zone-safety`（`x86_64` red zone 保护）；
- 入口注入发生在 LLVM IR 入口块；最终机器码中编译器仍可能在最前面生成函数 prologue，但注入会稳定位于入口区域、首条业务分支之前；
- 入口块不满足安全条件（如 `landingpad` / token / `indirectbr` / `callbr` 入口）时，默认整函数不注入以保证“有注入即有关键入口保护”；`entry_required = false` 可放宽为仅中间注入（无入口保护）；`invoke` 与 `musttail` 入口已支持注入；
- 模板函数按不同 `(asm_count, asm_garbage)` 规格池化生成（上限 16 份），注入点较多时不会线性增加临时函数数量；仍建议通过 `insert_count_max`、`insert_pct` 与 `other_pct` 控制规模；
- 反反汇编垃圾代码主要干扰线性反汇编与简单静态分析，不能替代完整的多层混淆或安全防护；
- `asm_count` 与 `asm_garbage` 是编译期宏参数，会改变生成模板的规模和内容。
