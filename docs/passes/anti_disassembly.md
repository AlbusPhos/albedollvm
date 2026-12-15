# AntiDisassembly (`ad`)

通过 [`anti-disassembly`](https://crates.io/crates/anti-disassembly) 过程宏编译反反汇编内联汇编模板函数，并在选定函数的基本块中注入对模板函数的调用；随后由原生 LLVM `AlwaysInlinerPass` 将模板内联到调用点，再由 `GlobalDCEPass` 清理已无引用的 internal 模板函数。

> [!IMPORTANT]
> 本 Pass 当前仅支持 `x86_64` 与 `x86` 目标架构；其他架构会记录警告并跳过，不修改 IR。

## 配置

```toml
[anti_disassembly]
enabled = true
other_pct = 0
max_sites_per_function = 1
block_pct = 100
count = 1
garbage = 8
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `0` | 未命中 `target_func` 规则的函数参与注入的概率（`0..=100`，越界截断） |
| `max_sites_per_function` | `usize` | `1` | 单函数最多插入多少个模板调用；`0` 修正为 `1` |
| `block_pct` | `u8` | `100` | 候选基本块被选为注入点的概率（`0..=100`，越界截断） |
| `count` | `u8` | `1` | 传给 `anti_disassembly!(count = ...)` 的块数量，允许范围 `1..=8` |
| `garbage` | `u8` | `8` | 传给 `anti_disassembly!(garbage = ...)` 的垃圾字节基准大小，允许范围 `1..=64` |

`red-zone-safety` 是临时模板工程的固定编译特性，不能通过配置关闭。

## 与 `target_func` 的配合

- 规则键：`anti_disassembly`
- 显式包含：强制为匹配函数启用注入；
- `exclude = true`：跳过匹配函数；
- 未命中规则（`Abstain`）：按 `other_pct` 抽样；
- 规则内可覆盖 `max_sites_per_function`、`block_pct`、`count`、`garbage`；`enabled` 与 `other_pct` 只能放在全局 `[anti_disassembly]`。

内联表示例：

```toml
[[target_func.rules]]
func = "sensitive_fn"
passes = {
    anti_disassembly = {
        max_sites_per_function = 2,
        block_pct = 100,
        count = 1,
        garbage = 12,
    },
}
```

子表写法（自动挂载到最近一条 `[[target_func.rules]]`）：

```toml
[[target_func.rules]]
func = "sensitive_fn"

[target_func.rules.passes.anti_disassembly]
max_sites_per_function = 1
count = 2
garbage = 16
```

## 注入与门控语义

- 只处理函数定义，跳过声明函数；
- 跳过带 `naked`、`returns_twice` 属性的函数；
- 跳过含 token 型指令、`musttail` 调用、`landingpad` 的块；
- 跳过以 `invoke` / `catchswitch` / `cleanupret` / `catchret` / `resume` / `indirectbr` / `callbr` 终结的块；
- 在选中的普通基本块终结符之前插入模板函数调用；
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
- 模板函数按注入点数量在编译期生成，注入点较多时会增加编译时间与代码体积，建议通过 `max_sites_per_function`、`block_pct` 与 `other_pct` 控制规模；
- 反反汇编垃圾代码主要干扰线性反汇编与简单静态分析，不能替代完整的多层混淆或安全防护；
- `count` 与 `garbage` 是编译期宏参数，会改变生成模板的规模和内容。
