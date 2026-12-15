# BasicBlockSplit (`bbs`)

将长基本块随机切分为多个子块，切分边由 `lib-unknown-opaque` 不透明谓词守卫；假分支插入克隆纯指令的垃圾块并汇回真实后继，破坏基本块的直块线性结构。

## 配置

```toml
[basic_block_split]
enabled = true
other_pct = 65
mandatory_blocks = 3
max_total_blocks = 512
min_block_insts = 5
min_segment_insts = 2
max_splits_per_block = 10
max_added_blocks = 30
bogus_min = 1
bogus_max = 3
pred_level = "fast"
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `65` | 未命中 `target_func` 规则的函数参与混淆的概率（`0..=100`，越界截断） |
| `mandatory_blocks` | `usize` | `3` | 概率未命中（或被非强制抽样）时仍强制切分最大的前 N 个可切分基本块 |
| `max_total_blocks` | `usize` | `512` | 函数基本块数超过该值时整函数跳过 |
| `min_block_insts` | `usize` | `5` | 基本块参与切分所需最小指令数（不含 PHI / dbg / alloca 与终结符） |
| `min_segment_insts` | `usize` | `2` | 每个子段最小指令数；`0` 会被修正为 `1` |
| `max_splits_per_block` | `usize` | `10` | 单块最大切分数；`0` 会被修正为 `1` |
| `max_added_blocks` | `usize` | `30` | 单函数新增块预算（切分子块 + 垃圾块）；达到后停止切分 |
| `bogus_min` | `usize` | `1` | 每条受守卫边生成的垃圾块最小值；`0` 会被修正为 `1` |
| `bogus_max` | `usize` | `3` | 垃圾块最大值；小于 `bogus_min` 时会被修正为 `bogus_min` |
| `pred_level` | `"fast"` / `"medium"` / `"heavy"` / `"mixed"` | `"fast"` | 不透明谓词强度层级；`mixed` 按 `fast:medium:heavy = 4:2:1` 加权随机选择 |

## 门控语义

整函数跳过：

- 只有声明、没有函数体的函数；
- EH personality 例程（当前按名称跳过 `rust_eh_personality`）；
- 没有任何基本块的函数；
- 基本块数超过 `max_total_blocks` 的函数；
- `target_func` 命中 `exclude = true` 规则，或命中仅指定给其他 Pass 的规则。

其余函数始终按块过滤受限块：

- 含 token 型指令（如 `catchpad` / `cleanuppad` 等 WinEH funclet）的块不参与切分；
- 含 `musttail` 调用的块不参与切分；
- 以 `invoke` / `catchswitch` / `cleanupret` / `catchret` / `resume` / `indirectbr` / `callbr` 终结的块不参与切分；
- `landingpad` 块始终不切分；
- 其余可切分块正常切分，PHI 节点由切分实现保证重连。

## 与 `target_func` 的配合

- 以规则键 `basic_block_split` 查询 `target_func`（`ModulePass::name()` 与日志展示使用 `PASS_NAME = "BasicBlockSplit"`）：`exclude` / 指定给其他 Pass → 跳过；显式启用 → `force = true`（不受 `other_pct` 限制，但 `mandatory_blocks` 的限制不再截断）；`Abstain` → 按 `other_pct` 抽样。
- `target_func` 规则可在 `passes.basic_block_split` 中按函数覆盖切分参数：

```toml
[[target_func.rules]]
func = "hot_function"
passes = {
    basic_block_split = {
        max_total_blocks = 64,
        min_block_insts = 8,
        min_segment_insts = 3,
        max_splits_per_block = 4,
        max_added_blocks = 12,
        bogus_min = 1,
        bogus_max = 2,
        pred_level = "heavy",
    },
}
```

也可使用 TOML 子表写法；它会自动归属到最近一条 `[[target_func.rules]]`：

```toml
[[target_func.rules]]
func = "hot_function"

[target_func.rules.passes.basic_block_split]
max_added_blocks = 12
pred_level = "heavy"
```

可覆盖字段：`max_total_blocks`、`min_block_insts`、`min_segment_insts`、`max_splits_per_block`、`max_added_blocks`、`bogus_min`、`bogus_max`、`pred_level`。未设置的字段以及空表 `basic_block_split = {}` 都继承全局 `[basic_block_split]` 配置；`enabled`、`other_pct` 和 `mandatory_blocks` 仅属于全局配置，不能在规则内覆盖。
- 只有第一条命中的启用规则生效；规则级配置只作用于该规则匹配到的函数，不会合并多条规则。
- 只有实际需要切分时才会编译并链接不透明谓词桩；谓词桩由 `rs2ir` 在 Pass 运行期编译，需要匹配的 Rust 工具链与 `rust-src`。生成 / 链接失败会记录错误并放弃本次改写。
- 示例中常用 `target_func` 仅指向自身 crate 并把 `other_pct`、`mandatory_blocks` 设为 `0`，避免把 `std` / `core` 依赖一起纳入切分。

## 限制与注意

- 新增块数（切分子块 + 垃圾块）受 `max_added_blocks` 预算约束；达到预算后停止继续切分。
- 改写涉及函数控制流图时必须返回 `PreservedAnalyses::None`；请参考 `src/passes/basic_block_split.rs` 的实现与测试。
