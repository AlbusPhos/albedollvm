# BasicBlockSplit (`bbs`)

纯基本块切分器：将长基本块随机切分为多个子块，并在切分点留下**无条件 `br`**。本 Pass 不链接任何运行期桩、不生成垃圾块、不需要 `rs2ir` / `rust-src`，只做保持语义的 CFG 结构切分。

切分产生的无条件边本身可以被后续 LLVM 优化合并，也容易被静态分析折叠，因此**混淆效果依赖 [`ControlFlowEntanglement`](control_flow_entanglement.md)（`cfe`）** 守卫这些边。推荐固定流水线：

```bash
RUSTFLAGS="-Z llvm-plugins=/path/to/libalbedollvm.so -C passes=bbs,cfe" \
OLLVM_CONFIG=/path/to/ollvm.toml \
  cargo +nightly build --release
```

只运行 `bbs` 时仅获得块布局与直块结构变化，不提供不透明谓词或假边保护。

## 配置

```toml
[basic_block_split]
enabled = true
other_pct = 65
max_added_blocks = 96
split_pct = 75
skip_total_blocks = 4096
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `65` | 未命中 `target_func` 规则的函数参与切分的概率（`0..=100`，越界截断）；`0` 表示不自动选函数 |
| `max_added_blocks` | `usize` | `96` | 单函数新增**切分子块**预算硬上限；每次切分消耗 1 个预算，`0` 表示不切分 |
| `split_pct` | `u8` | `75` | 单函数目标新增块预算利用率（`0..=100`，越界截断）；`0` 表示不切分 |
| `skip_total_blocks` | `usize` | `4096` | 函数原始基本块数超过该值时整函数跳过（编译开销安全阀）；`0` 表示不设上限（负值告警后按 `0` 处理） |

### 内部切分策略

以下结构参数为内部常量，不通过配置暴露：

- `MIN_SEGMENT_INSTS = 2`：每个切分子段的最小指令数；
- `MIN_BLOCK_INSTS = 4`（`2 × MIN_SEGMENT_INSTS`）：候选基本块最小可切指令数（不含 PHI / dbg / alloca、入口与 pad 钉住指令、终结符）。

选中函数后的切分流程：

1. 收集可切分基本块并按指令数**从大到小**排序；
2. 计算目标预算 `target = ceil(max_added_blocks * split_pct / 100)`；
3. 每个块按凹曲线决定目标刀数 `cuts = min(cap, curve(len), remaining)`：
   - `cap = floor(len / 2) - 1`：块容量硬上限；
   - `curve(len) = ceil(sqrt(ceil(len / 2))) - 1`：随块增大增速逐渐减慢的凹曲线；
   - `remaining`：剩余目标预算，逐块扣减直到耗尽；
4. 在块内按 `MIN_SEGMENT_INSTS` 随机选择切点并留下无条件 `br`。

曲线示例（`MIN_SEGMENT_INSTS = 2`）：

| 块指令数 | 块容量 `cap` | 曲线目标刀数 |
|---:|---:|---:|
| 4 | 1 | 1 |
| 5 | 1 | 1 |
| 10 | 4 | 2 |
| 20 | 9 | 3 |
| 40 | 19 | 4 |
| 80 | 39 | 6 |
| 160 | 79 | 8 |

预算为上限而非强制配额：若候选块的曲线目标刀数之和小于目标预算，剩余预算不会强行消耗。

## 门控语义

整函数跳过：

- 只有声明、没有函数体的函数；
- EH personality 例程（当前按名称跳过 `rust_eh_personality`）；
- 带 `naked` 或 `returns_twice` 属性的函数；
- 没有任何基本块的函数；
- 原始基本块数超过 `skip_total_blocks`（默认 `4096`）的函数；
- `target_func` 命中 `exclude = true` 规则，或命中仅指定给其他 Pass 的规则；
- 未命中 `target_func` 规则且未通过 `other_pct` 抽样。

其余函数按块计算“可切区间”，不再整块拒绝：

- 入口块：静态 `alloca`、`llvm.localescape`、`llvm.stackprotector`、`llvm.coro.*` 等必须留在入口块的指令被钉住，合法切点严格位于最后一条钉住指令之后；
- EH pad 块（`landingpad` / `catchpad` / `cleanuppad`）：pad 指令钉在块首，只切 pad 之后的后缀；
- `catchswitch` 块整体不切分；
- `invoke` / `callbr` / `indirectbr` / `resume` / `catchret` / `cleanupret` 终结的块可切分：终结符始终留在尾块，`unwind` 边与间接跳转目标不受影响；
- 含 `musttail` 调用的块可切分：切分保证尾段至少 `MIN_SEGMENT_INSTS` 条指令，`musttail` 调用与 `ret` 始终同块相邻；
- 带 `"funclet"` operand bundle 的调用可随切分移动（切分不跨出所在 funclet 区域）；
- PHI 节点由切分实现保证重连。

## 与 `target_func` 的配合

- 以规则键 `basic_block_split` 查询 `target_func`（`ModulePass::name()` 与日志展示使用 `PASS_NAME = "BasicBlockSplit"`）：`exclude` / 指定给其他 Pass → 跳过；显式启用 → 直接选中该函数（不受 `other_pct` 限制）；`Abstain` → 按 `other_pct` 抽样，未命中则跳过。
- `target_func` 规则可在 `passes.basic_block_split` 中按函数覆盖切分配置：

```toml
[[target_func.rules]]
func = "hot_function"
passes = {
    basic_block_split = {
        max_added_blocks = 12,
        split_pct = 50,
        skip_total_blocks = 64,
    },
    control_flow_entanglement = {},
}
```

也可使用 TOML 子表写法；它会自动归属到最近一条 `[[target_func.rules]]`：

```toml
[[target_func.rules]]
func = "hot_function"

[target_func.rules.passes.basic_block_split]
max_added_blocks = 12
split_pct = 50
skip_total_blocks = 64
```

可覆盖字段：`max_added_blocks`、`split_pct`、`skip_total_blocks`。未设置的字段以及空表 `basic_block_split = {}` 都继承全局 `[basic_block_split]` 配置；`enabled` 和 `other_pct` 仅属于全局配置，不能在规则内覆盖。规则表同样拒绝未知字段。

> 注意：`target_func` 的规则是显式分配的；如果希望同一函数同时参与 `bbs` 与 `cfe`，`passes` 中需要同时列出 `basic_block_split` 与 `control_flow_entanglement`（或使用空 `passes` 通配规则），否则 cfe 会因函数被“指定给其他 Pass”而跳过。
- 只有第一条命中的启用规则生效；规则级配置只作用于该规则匹配到的函数，不会合并多条规则。
- 示例中常用 `target_func` 仅指向自身 crate 并把 `other_pct` 设为 `0`，避免把 `std` / `core` 依赖一起纳入切分。
- `[basic_block_split]` 全局段与规则覆盖表均使用 `deny_unknown_fields`，未知字段会在配置解析时报错。

## 切分不变量

- `max_added_blocks` 与 `split_pct` 共同控制单函数新增块预算上限与目标，预算耗尽后停止切分；没有可切分函数时不产生任何 IR 修改并返回 `PreservedAnalyses::All`，一旦发生切分返回 `PreservedAnalyses::None`。
- 本 Pass 只依赖 LLVM IR 改写，不链接谓词桩、不创建函数级 state / scratch 全局量，也不触发 `rs2ir` 编译，因此对额外 Rust 工具链与 `rust-src` 无要求。
- 与 `cfe` 组合时务必保证 `bbs` 在 `cfe` 之前运行：`bbs` 新建的无条件边只有先存在，后续 `cfe` 才能将其改写为不透明谓词守卫的条件边。
