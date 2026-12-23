# ControlFlowFlattening (`cff`)

将函数控制流改写为状态机分发器：入口块切出原函数体并初始化栈上 PRNG 状态，所有原基本块被随机排序并由 switch 分发；编码/解码由函数外的 `lib-unknown-rand` helper 推进状态。

## 配置

```toml
[control_flow_flattening]
enabled = true
other_pct = 65
skip_total_blocks = 4096
max_native_switch_cases = 2048
max_total_switch_cases = 4096
max_fix_stack_iters = 1024
decoy_cases_pct = 25
dispatch = "xoshiro"
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `65` | 未命中 `target_func` 规则的函数参与平坦化的概率（`0..=100`，越界截断） |
| `skip_total_blocks` | `usize` | `4096` | 函数原始基本块数超过该值时整函数跳过（安全阀）；`0` 表示无上限（负值告警后按 `0` 处理） |
| `max_native_switch_cases` | `usize` | `2048` | 原生 switch 的 case 数超过该值时整函数跳过；`0` 表示不允许含 switch 的函数 |
| `max_total_switch_cases` | `usize` | `4096` | 函数内全部原生 switch 的 case 总数上限（逐 case 线性展开的总预算）；`0` 表示无上限 |
| `max_fix_stack_iters` | `usize` | `1024` | SSA 降级（PHI/跨块值降为栈槽）最大迭代次数；跨块使用的 PHI 结果需要两轮降级，有效下限为 `2`，`0` / `1` 修正为 `2` |
| `decoy_cases_pct` | `u8` | `25` | 诱饵 case 数量占函数原始基本块数的百分比（`0..=100`，越界截断）；诱饵数 `= ceil(blocks * decoy_cases_pct / 100)`，`0` 表示不生成诱饵 |
| `dispatch` | `"splitmix64"` / `"xoshiro"` / `"cwg"` | `"xoshiro"` | 直接指定使用的 PRNG 调度器：`SplitMix64` / `Xoshiro256PlusPlus` / `Cwg64` |


## 门控语义

整函数跳过：

- 只有声明、没有任何基本块的函数；
- 基本块数小于 2 或超过 `skip_total_blocks` 的函数（`skip_total_blocks = 0` 时不设上限）；
- 含 EH pad（`landingpad` / `catchpad` / `cleanuppad` / `catchswitch`）且基本块数超过 512 的函数。512 是 cleanup 支配分析上限，不是 `skip_total_blocks`：超过后无法区分“没有 cleanup”与“算不出来”，因此在任何平坦化改写之前整函数跳过。不含 EH pad 的大函数不受该上限影响；
- 存在指向入口块后继的函数；
- 含 `naked` / `returns_twice` / `presplitcoroutine` 属性的函数、`rust_eh_personality` 与 `_llvm_cff_*` PRNG helper 函数；
- 入口块含 `inalloca` 的函数（栈布局约束要求其保持在入口块且不被后续改写打乱）；入口块的动态大小 alloca 不再跳过：切分点取在最后一个 alloca 之后，保证全部 alloca 留在入口块；
- 非 entry 块 alloca 的指针逃出该块、且被 `llvm.lifetime.*` / `llvm.gcroot` / `llvm.stackprotector` / `llvm.localescape` / `llvm.localrecover` / `llvm.invariant.*` 等结构约束 intrinsic 使用的函数；不逃出块或只有普通使用者的 alloca 允许被 `fixStack` 降级；
- 含 target extension / `x86_amx` 等不支持栈槽降级结果类型（含嵌套在聚合类型中）且该值会被降级（PHI 或逃出块）的函数；
- 含 `returns_twice` 调用点（如 `setjmp` / `llvm.eh.sjlj.*`；经 `GlobalAlias` 链调用同样识别）或 `llvm.localescape` / `llvm.localrecover` / `llvm.coro.*` / `llvm.experimental.deoptimize` 等入口块/协程/去优化敏感 intrinsic 的函数；`llvm.experimental.deoptimize` 仅在其返回值只被紧邻 `ret` 使用时豁免；
- 含 `indirectbr` / `callbr` 或未知带后继终结指令的函数；
- 含原生 switch 且其 case 数超过 `max_native_switch_cases`（`0` 表示禁止任何 switch，包括无 case 的 switch），或全部 switch case 总数超过 `max_total_switch_cases` 的函数；
- 缺少终结指令或终结符形态（switch 条件/默认目标/case、分支后继/条件）无法安全改写的函数；
- `target_func` 命中 `exclude = true` 规则，或命中仅指定给其他 Pass 的规则；
- 未命中 `target_func` 规则且未通过 `other_pct` 抽样的函数。

不可达基本块在平坦化前先删除（先断开值与块引用、重建可达块 PHI）；若不可达块的地址被 `blockaddress` 取用或死块内含 EH 指令，则无法安全删除并整函数跳过。入口块切分点保证全部 alloca（静态、动态、`inalloca` 除外已跳过）留在入口块。

## EH 岛（Itanium 与 WinEH）

异常相关结构按“岛”处理，岛永不作为 switch case，其终结符也永不改写：

- 岛成员：`invoke` 块、EH pad 块（`landingpad` / `catchpad` / `cleanuppad` / `catchswitch`）、WinEH funclet 区域（被 pad 支配直到 `catchret` / `cleanupret` 的块）、以及 invoke 正常边桥接块；
- 进入岛：普通终结符指向岛时，额外生成一个 trampoline case（`cff.island_*`），由它无条件跳入岛；pad 块只能由 invoke 的 unwind 边或 `catchswitch` 进入（verifier 约束），因此不生成指向 pad 的 trampoline；
- 离开岛：岛终结符保持原样（`invoke`、`resume`、`catchret`、`cleanupret`、`catchswitch`、funclet 内部 `br`），从岛指向普通块的边直连目标，目标块结束时再写下一状态；
- invoke 结果：`fixStack` 不降级 invoke 结果；正常边插入桥接块（`cff.invoke.bridge`），在此把结果一次性 store 到入口专属栈槽，并把正常后继 PHI 中来自 invoke 块的入边改为从桥接块取值，避免 `DemoteRegToStack` 对终结符结果不收敛；
- token 结果（`catchswitch` / `catchpad` / `cleanuppad`）同样不降级，其使用都在 funclet 岛内；
- Itanium cleanup 区域必须闭环：被 `landingpad` 支配的区域若仍能回到普通控制流，整函数跳过。该区域内的栈槽值只有在原 CFG 路径上才保证已初始化，区域重新汇入分发器会破坏这一动态支配关系（实测会破坏 `thread_rng` 的 `Rc` 引用计数）。支配分析在基本块数超过 512 时不再计算；含 EH pad 的函数因此整函数跳过。插入 invoke 桥接或切分入口后若块数越过该上限且函数仍含 EH，中止后续终结符改写，且不生成 `cff.loopEntry`；
- pad 块内的 PHI 降级 store 由后处理挪到 pad 指令之后，保证 pad 始终是块首非 PHI 指令；无法挪动时整函数跳过。

## 与 `target_func` 的配合

- 规则键：`control_flow_flattening`
- 显式包含：强制启用并绕过 `other_pct`；
- `exclude = true`：跳过匹配函数；
- 未命中规则（`Abstain`）：按 `other_pct` 抽样；
- 规则内可覆盖 `skip_total_blocks`、`max_native_switch_cases`、`max_total_switch_cases`、`max_fix_stack_iters`、`decoy_cases_pct`、`dispatch`；`enabled` 与 `other_pct` 只能放在全局 `[control_flow_flattening]`。规则级 `skip_total_blocks` 省略或为负时视为未设置并继承全局值；显式 `0` 才表示该规则无上限。全局字段的负值仍告警后按 `0`（无上限）处理。

```toml
[[target_func.rules]]
func = "hot_function"
passes = {
    control_flow_flattening = {
        skip_total_blocks = 64,
        decoy_cases_pct = 25,
        dispatch = "cwg",
    },
}
```

子表写法：

```toml
[[target_func.rules]]
func = "hot_function"

[target_func.rules.passes.control_flow_flattening]
skip_total_blocks = 64
dispatch = "splitmix64"
```

## 状态机与 PRNG helper

- 先把 PHI（含无使用者 PHI 的清理）与跨块 SSA 值降级为入口块栈槽（`fixStack`），并将 entry 内的静态 alloca 归位到入口块头部；含非 entry 块 alloca 的函数已在门控阶段跳过，因此 `fixStack` 不会降级这类 alloca 指针；跨块使用的 PHI 结果经 `DemotePHIToStack` 会产生需二次降级的 reload（迭代下限见上表）；降级栈槽的访问均使用 volatile，避免后续 SROA/mem2reg 将其重新提升为 SSA；
- 在入口块分配不透明 PRNG 状态槽（`256 B`、`align 16`）与 switch 密文槽，初始化时生成初始状态与首轮密文；
- 原基本块随机排序并分配非 0 且互异的 case 值，switch 默认目标为 `cff.loopEnd`；
- 每个原基本块末尾将下一 case 值编码写回密文槽并跳回循环（`ret` / `unreachable` 等无后继终结块保持原终结符不变）；原生 switch 改写为 `icmp/select` 链；
- `dispatch` 指定使用的 PRNG 调度器，其 `init` / `peek` / `consume` helper 由 `rs2ir` 编译 `lib-unknown-rand` 源码生成并内部化链接进当前模块：
  - `dispatch = "splitmix64"` → `rngs::splitmix64::SplitMix64`；
  - `dispatch = "xoshiro"` → `rngs::xoshiro::Xoshiro256PlusPlus`；
  - `dispatch = "cwg"` → `rngs::cwg::Cwg64`。
- `peek` 生成并缓存下一个 key（不消费 pending），`consume` 取回 pending 并清空；该协议保证 `encodeNext` 与下一轮 `loopEntry` 解码使用同一个 key。
- PRNG 状态位于被处理函数的栈上而非全局静态，重复递归调用、多线程并发调用与异步状态机交错时互不影响；仅当当前模块确实需要平坦化函数时才按需编译并链接对应族的 helper IR。

## 限制与注意事项

- 本 Pass 依赖 `rs2ir` 编译 helper 桩，需要与当前工具链匹配的 Rust 工具链（触发 `-Z build-std` 回退时还需 `rust-src`）；测试配置中需提供 `[rust_toolchain] toolchain = "__TEST_TOOLCHAIN__"`；
- 每次函数调用都会执行一次 helper init（`from_seed` 开销随生成器族不同），热路径极高频调用的小函数应结合 `target_func` 排除或选择轻量生成器；
- 每个被平坦化函数固定增加上述 PRNG 状态槽以及若干 SSA 降级栈槽；深递归、中断/受限栈环境需评估栈帧膨胀风险；
- `musttail` 调用不阻止平坦化：入口新增栈槽后 `llc -O2` 仍在尾 `jmp` 前释放整个栈帧（`addq` 栈大小 + `popq`），`musttail` 与 `ret` 的相邻关系由 `fixStack` 后校验保持（被破坏时跳过该函数）；
- 函数平坦化会显著增加基本块数量与编译时间，建议通过 `skip_total_blocks`、`decoy_cases_pct` 与 `other_pct` 控制规模；原生 switch 会按 case 数线性展开为 `icmp/select` 链，请关注 `max_native_switch_cases` 与函数级总量 `max_total_switch_cases` 对指令数的影响；
- 完整且 ABI 兼容（函数类型、C 调用约定、无 `byval` / `sret` / `inalloca` 等 ABI 参数属性）的 `_llvm_cff_*` helper 定义会被复用；定义不完整或 ABI 不匹配时，只让该生成器族失效：以唯一 `_llvm_cff_*_<随机后缀>` internal 名字重新链接一份 helper 副本并告警，不影响其它族与整模块平坦化；仅有声明时会重新链接 helper 定义覆盖声明；
- 改写涉及函数控制流图时必须返回 `PreservedAnalyses::None`；
- WinEH 的运行期行为只在 Windows 目标上可验证；非 Windows 宿主仅通过 `opt -passes=cff,verify` 与 `llc -mtriple=x86_64-pc-windows-msvc` 做静态校验；
- Itanium cleanup 区域未闭环（如异常路径汇入普通合并块）的函数仍整函数跳过，EH 覆盖范围受该保守门控限制。含 EH pad 且基本块数超过 512 的函数同样整函数跳过，因为 cleanup 支配关系无法在该上限内计算。
