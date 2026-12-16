# AntiDisassembly (`ad`)

通过 [`anti-disassembly`](https://crates.io/crates/anti-disassembly) 过程宏编译反反汇编内联汇编模板函数，并在选定函数的入口块及可选中间基本块中注入对模板函数的调用；随后由原生 LLVM `AlwaysInlinerPass` 将模板内联到调用点，再由 `GlobalDCEPass` 清理已无引用的 internal 模板函数。

> [!IMPORTANT]
> 本 Pass 当前仅支持 `x86_64` 与 `x86` 目标架构；其他架构会记录警告并跳过，不修改 IR。

## 效果展示

以下截图来自 IDA 对注入后的 `x86_64` 示例程序（`demo_cargo` 的 `atest`）的分析结果。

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
other_pct = 5
insert_count_max = 0
insert_pct = 45
asm_count = 1
asm_garbage = 2
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `5` | 未命中 `target_func` 规则的函数参与注入的概率（`0..=100`，越界截断） |
| `insert_count_max` | `usize` | `0` | 入口之外的额外中间注入点上限（不含入口注入）；`0` 表示仅入口注入，允许范围 `0..=64`，越界截断 |
| `insert_pct` | `u8` | `45` | 已选中的函数追加中间注入点的概率（`0..=100`，越界截断）；仅 `insert_count_max > 0` 时生效 |
| `asm_count` | `u8` | `1` | 传给 `anti_disassembly!(count = ...)` 的每个注入点 gadget 数量，允许范围 `1..=8` |
| `asm_garbage` | `u8` | `2` | 传给 `anti_disassembly!(garbage = ...)` 的垃圾字节基准大小，允许范围 `1..=64` |

`red-zone-safety` 是临时模板工程的固定编译特性，不能通过配置关闭。


## 与 `target_func` 的配合

- 规则键：`anti_disassembly`
- 显式包含：强制为匹配函数启用注入，**入口一定注入**；
- `exclude = true`：跳过匹配函数；
- 未命中规则（`Abstain`）：按 `other_pct` 抽样；命中抽样后入口同样必然注入；
- 规则内可覆盖 `insert_count_max`、`insert_pct`、`asm_count`、`asm_garbage`；`enabled` 与 `other_pct` 只能放在全局 `[anti_disassembly]`。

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
- **入口必注**：函数被选中（规则显式包含或 `other_pct` 抽样命中）后，先检查入口块是否满足安全条件；
  - 满足时无条件在入口块开头（首个非 PHI、非前导 `alloca` 指令之前）插入一个模板调用；
  - 不满足时跳过整函数并记录告警，不会降级为仅中间注入；
- **额外中间注入点**：仅当 `insert_count_max > 0` 且按 `insert_pct` 概率命中时，从除入口块外的安全基本块中均匀随机抽取至多 `insert_count_max` 个，插入到各基本块终结符之前；
- 跳过含 token 型指令、`musttail` 调用、`landingpad` 的块；
- 跳过以 `invoke` / `catchswitch` / `cleanupret` / `catchret` / `resume` / `indirectbr` / `callbr` 终结的块；
- 每个注入点对应一次独立的 `anti_disassembly!` 宏展开模板，避免所有位置复用同一份随机汇编；
- 模板函数链接后设为 `internal`，清除 `noinline` 并显式设置 `alwaysinline`，同时移除临时函数自带的 `target-cpu` / `target-features` / `tune-cpu` 字符串属性，避免与宿主函数的属性不兼容导致 `AlwaysInliner` 拒绝内联。

## 原生管线

在 `-C passes=ad` / `-C passes=anti_disassembly` 回调中按顺序追加：

```text
AntiDisassemblyPass
  → AlwaysInlinerPass
  → GlobalDCEPass
```

`AlwaysInlinerPass` 内联模板函数并保留内联汇编的 `sideeffect`、`alignstack`、`inteldialect` 与约束字符串；`GlobalDCEPass` 清理已无引用的 internal 模板函数。测试或调试时可通过 `-C passes=ad,verify` 追加 LLVM verifier。

## 限制与注意事项

- 仅支持 `x86` / `x86_64`，AArch64 等其他架构会跳过；
- `anti_disassembly!` 会真实执行栈操作与内联汇编，固定使用 `red-zone-safety`；
- 入口注入发生在 LLVM IR 入口块；最终机器码中编译器仍可能在最前面生成函数 prologue，但注入会稳定位于入口区域、首条业务分支之前；
- 入口块不满足安全条件（如 `musttail` 入口）时整函数不注入，以保证“有注入即有关键入口保护”；
- 模板函数按注入点数量在编译期生成，注入点较多时会增加编译时间与代码体积，建议通过 `insert_count_max`、`insert_pct` 与 `other_pct` 控制规模；
- 反反汇编垃圾代码主要干扰线性反汇编与简单静态分析，不能替代完整的多层混淆或安全防护；
- `asm_count` 与 `asm_garbage` 是编译期宏参数，会改变生成模板的规模和内容。
