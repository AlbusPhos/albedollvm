# ControlFlowFlattening (`cff`)

将函数控制流改写为状态机分发器：入口块切出原函数体并初始化栈上 PRNG 状态，所有原基本块被随机排序并由 switch 分发；编码/解码由函数外的 `lib-unknown-rand` helper 推进状态，不迁移旧实现中的 XorDelta 编码器。

## 配置

```toml
[control_flow_flattening]
enabled = true
other_pct = 65
max_flatten_blocks = 100
max_native_switch_cases = 512
max_fix_stack_iters = 100
decoy_cases = 3
splitmix64_weight = 60
xoshiro_weight = 75
cwg_weight = 50
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `65` | 未命中 `target_func` 规则的函数参与平坦化的概率（`0..=100`，越界截断） |
| `max_flatten_blocks` | `usize` | `100` | 函数基本块数超过该值时整函数跳过；`0` 修正为 `1` |
| `max_native_switch_cases` | `usize` | `512` | 原生 switch 的 case 数超过该值时整函数跳过；`0` 表示不允许含 switch 的函数 |
| `max_fix_stack_iters` | `usize` | `100` | SSA 降级（PHI/跨块值降为栈槽）最大迭代次数；`0` 修正为 `1` |
| `decoy_cases` | `usize` | `3` | 诱饵 case 基础数量，PRNG 编码器额外叠加 0~3 个随机诱饵；上限 `64` |
| `splitmix64_weight` | `u32` | `60` | `SplitMix64` 编码器权重（`0..=100`） |
| `xoshiro_weight` | `u32` | `75` | `Xoshiro256PlusPlus` 编码器权重（`0..=100`） |
| `cwg_weight` | `u32` | `50` | `Cwg64` 编码器权重（`0..=100`），仅函数基本块数 `>= 15` 时可用 |

所有编码器权重均为 0 时，在可用编码器族中均匀随机兜底。

## 门控语义

整函数跳过：

- 只有声明、没有任何基本块的函数；
- 基本块数小于 2 或超过 `max_flatten_blocks` 的函数；
- 含 `naked` / `returns_twice` 属性、`_llvm_cff_*` PRNG helper 函数；
- 含 token 型指令（`catchpad` / `cleanuppad` 等）、`landingpad` 或 `musttail` 调用的函数；
- 含 `invoke` / `catchswitch` / `cleanupret` / `catchret` / `resume` / `indirectbr` / `callbr` 或未知带后继终结指令的函数；
- 原生 switch case 数超过 `max_native_switch_cases` 的函数；
- `target_func` 命中 `exclude = true` 规则，或命中仅指定给其他 Pass 的规则；
- 未命中 `target_func` 规则且未通过 `other_pct` 抽样的函数。

## 与 `target_func` 的配合

- 规则键：`control_flow_flattening`
- 显式包含：强制启用并绕过 `other_pct`；
- `exclude = true`：跳过匹配函数；
- 未命中规则（`Abstain`）：按 `other_pct` 抽样；
- 规则内可覆盖 `max_flatten_blocks`、`max_native_switch_cases`、`max_fix_stack_iters`、`decoy_cases`、`splitmix64_weight`、`xoshiro_weight`、`cwg_weight`；`enabled` 与 `other_pct` 只能放在全局 `[control_flow_flattening]`。

```toml
[[target_func.rules]]
func = "hot_function"
passes = {
    control_flow_flattening = {
        max_flatten_blocks = 64,
        decoy_cases = 4,
        xoshiro_weight = 100,
        splitmix64_weight = 0,
        cwg_weight = 0,
    },
}
```

子表写法：

```toml
[[target_func.rules]]
func = "hot_function"

[target_func.rules.passes.control_flow_flattening]
max_flatten_blocks = 64
xoshiro_weight = 100
```

## 状态机与 PRNG helper

- 先把 PHI 与跨块 SSA 值降级为入口块栈槽（`fixStack`），并将静态 alloca 提升到入口块头部；
- 在入口块分配不透明 PRNG 状态槽（`256 B`、`align 16`）与 switch 密文槽，初始化时生成初始状态与首轮密文；
- 原基本块随机排序并分配非 0 且互异的 case 值，switch 默认目标为 `cff.loopEnd`；
- 每个原基本块末尾将下一 case 值编码写回密文槽并跳回循环；原生 switch 改写为 `icmp/select` 链；
- 编码器族的 `init` / `peek` / `consume` helper 由 `rs2ir` 编译 `lib-unknown-rand` 源码生成并内部化链接进当前模块：
  - `SplitMix64` → `rngs::splitmix64::SplitMix64`；
  - `Xoshiro256PlusPlus` → `rngs::xoshiro::Xoshiro256PlusPlus`；
  - `Cwg64` → `rngs::cwg::Cwg64`。
- `peek` 生成并缓存下一个 key（不消费 pending），`consume` 取回 pending 并清空；该协议保证 `encodeNext` 与下一轮 `loopEntry` 解码使用同一个 key。
- PRNG 状态位于被处理函数的栈上而非全局静态，重复递归调用、多线程并发调用与异步状态机交错时互不影响；仅当当前模块确实需要平坦化函数时才按需编译并链接对应族的 helper IR。

## 限制与注意事项

- 本 Pass 依赖 `rs2ir` 编译 helper 桩，需要与当前工具链匹配的 Rust 工具链与 `rust-src`；测试配置中需提供 `[rust_toolchain] toolchain = "__TEST_TOOLCHAIN__"`；
- 旧 `CFO_*` 环境变量不再读取，旧 `__OLLVM_PASS_OBFUSCATE_FORCE__` 内联汇编强制标记也不再识别，请迁移到 `[control_flow_flattening]` 配置段与显式 `target_func` 规则；
- 不迁移旧 XorDelta 编码器；旧 PCG32 编码器由 `Cwg64` 取代并保留 `>= 15` 基本块的门槛；
- 每次函数调用都会执行一次 helper init（`from_seed` 开销随生成器族不同），热路径极高频调用的小函数应结合 `target_func` 排除或选择轻量生成器；
- 函数平坦化会显著增加基本块数量与编译时间，建议通过 `max_flatten_blocks`、`decoy_cases` 与 `other_pct` 控制规模；
- 改写涉及函数控制流图时必须返回 `PreservedAnalyses::None`。
