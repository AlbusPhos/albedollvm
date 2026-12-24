# ControlFlowEntanglement (`cfe`)

控制流边纠缠：将选中函数中的**无条件 `br`**、条件分支 `br i1`、`switch` 目标与 `invoke` 正常后继改写为不透明谓词守卫的边。守卫边的一侧保留真实后继，另一侧（假边）按概率指向同函数内的真实基本块或注入的克隆假块子图；假块在运行期永远不会执行，但会通过多出口、交叉边与假环增加静态 CFG 复杂度。条件分支 / switch / invoke 通过新建 trampoline 块承接原目标，并同步重写目标块的 PHI incoming 前驱。

`cfe` 可独立作用于函数原有的无条件 `br`（循环回边、入口跳转、汇合边等），也可与 [`BasicBlockSplit`](basic_block_split.md) 组合：`bbs` 先切分长基本块产生更多无条件边，`cfe` 再统一守卫。推荐顺序：

```bash
RUSTFLAGS="-Z llvm-plugins=/path/to/libalbedollvm.so -C passes=bbs,cfe" \
OLLVM_CONFIG=/path/to/ollvm.toml \
  cargo +nightly build --release
```

## 配置

```toml
[control_flow_entanglement]
enabled = true
other_pct = 65
skip_total_blocks = 4096
max_added_blocks = 384
uncond_pct = 70
cond_br_pct = 70
switch_pct = 70
invoke_pct = 70
twin_pct = 70
pred_level = "mixed"
real_block_pct = 75
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_pct` | `u8` | `65` | 未命中 `target_func` 规则的函数参与纠缠的概率（`0..=100`，越界截断） |
| `skip_total_blocks` | `usize` | `4096` | 函数原始基本块数超过该值时整函数跳过（安全阀）；`0` 表示不设上限（负值告警后按 `0` 处理） |
| `max_added_blocks` | `usize` | `384` | 单函数新增块预算硬上限（trampoline、twin 与克隆垃圾块），独立于 `skip_total_blocks`；站点处理前按最坏情况预留，放不下则跳过该站点，`switch` 目标数按剩余预算封顶；`0` 表示不处理站点 |
| `uncond_pct` | `u8` | `70` | 无条件 `br` 不会被 `twin_pct` 命中时，参与普通不透明谓词守卫的概率（`0..=100`，越界截断） |
| `cond_br_pct` | `u8` | `70` | 条件分支 `br i1` 参与 trampoline 纠缠的概率；两个目标边分别生成守卫 trampoline（`0..=100`，越界截断） |
| `switch_pct` | `u8` | `70` | `switch` 参与目标 trampoline 纠缠的概率；仅改写出现次数为 1 的唯一后继目标，重复 case 目标保持直连（`0..=100`，越界截断） |
| `invoke_pct` | `u8` | `70` | `invoke` 正常后继边参与 trampoline 纠缠的概率；unwind 边与 `landingpad` 不变（`0..=100`，越界截断） |
| `twin_pct` | `u8` | `70` | 无条件边改写为运行期可变的“语义双胞胎”分支的概率；两条路径最终都到达真实后继，其中一条经过纯计算 twin 块（`0..=100`，越界截断）。命中时优先按 twin 处理，否则再按 `uncond_pct` 决定是否走普通谓词守卫 |
| `pred_level` | `"fast"` / `"medium"` / `"heavy"` / `"mixed"` | `"mixed"` | 不透明谓词强度层级；`mixed` 按 `fast:medium:heavy = 4:2:1` 加权随机选择 |
| `real_block_pct` | `u8` | `75` | 每条受守卫边的假分支目标使用同函数原始真实基本块的概率（`0..=100`，越界截断）。命中且存在满足 SSA/EH 约束的候选真实块时直接连到该真实块且不生成垃圾块；允许目标块含 PHI（补 `undef` incoming）；未命中、无候选、函数块数超过 512 或模拟预算耗尽时回退生成克隆垃圾块 |

单函数改写过程中的膨胀由上表 `max_added_blocks` 控制：站点处理前按最坏情况预留预算，剩余预算不足时跳过该站点并记录日志（不会中途留下半成品改写），`switch` 只按剩余预算改写目标数。`skip_total_blocks` 仅作为输入函数规模的跳过阈值，二者相互独立。

## 门控语义

整函数跳过：

- 只有声明、没有函数体的函数；
- EH personality 例程（当前按名称跳过 `rust_eh_personality`）；
- 带 `naked` 或 `returns_twice` 属性的函数；
- 没有任何基本块的函数；
- 原始基本块数超过 `skip_total_blocks` 的函数；
- 协程函数（含 `presplitcoroutine` 属性或 `llvm.coro.*` intrinsic）；
- `target_func` 命中 `exclude = true` 规则，或命中仅指定给其他 Pass 的规则；
- 未命中 `target_func` 规则且未通过 `other_pct` 抽样。

逐边过滤：

- 无条件 `br` 按 `twin_pct`（优先）与 `uncond_pct` 抽样；自环无条件边不参与 twin / 普通守卫改写（避免退化自循环双胞胎分支）；条件分支、`switch` 与 `invoke` 正常边分别按 `cond_br_pct` / `switch_pct` / `invoke_pct` 独立抽样；
- `resume` / `unreachable` / `catchswitch` / `cleanupret` / `catchret` / `indirectbr` / `callbr` 等终结符不改写；
- 含 token 型指令的块跳过；`switch` 同一目标存在多条 case 边时该目标保持直连（避免多前驱边 PHI 折叠歧义）；
- `landingpad` 块（即使前导 PHI 使其首条指令不是 `landingpad`，只要块内含 `landingpad` 即识别为 EH pad 块）以及目标为 `landingpad` / funclet（含 token）块的边跳过；`invoke` 正常目标与 unwind 目标相同则跳过；
- 函数内由 CFE 自己生成的前缀为 `__llvm_cfe_blk` 的假块不作为边源、trampoline 目标或真实块候选，避免重复包裹或嵌套生成假块。

## 与 `target_func` 的配合

- 以规则键 `control_flow_entanglement` 查询 `target_func`（`ModulePass::name()` 与日志展示使用 `PASS_NAME = "ControlFlowEntanglement"`）：`exclude` / 指定给其他 Pass → 跳过；显式启用 → 不受 `other_pct` 限制；`Abstain` → 按 `other_pct` 抽样。
- `target_func` 规则可在 `passes.control_flow_entanglement` 中按函数覆盖参数：

```toml
[[target_func.rules]]
func = "hot_function"
passes = {
    basic_block_split = {},
    control_flow_entanglement = {
        skip_total_blocks = 64,
        real_block_pct = 50,
        pred_level = "heavy",
    },
}
```

也可使用 TOML 子表写法；它会自动归属到最近一条 `[[target_func.rules]]`：

```toml
[[target_func.rules]]
func = "hot_function"

[target_func.rules.passes.control_flow_entanglement]
skip_total_blocks = 64
pred_level = "heavy"
```

可覆盖字段：`skip_total_blocks`、`max_added_blocks`、`uncond_pct`、`pred_level`、`real_block_pct`、`cond_br_pct`、`switch_pct`、`invoke_pct`、`twin_pct`。未设置的字段以及空表 `control_flow_entanglement = {}` 都继承全局 `[control_flow_entanglement]` 配置；`enabled` 与 `other_pct` 仅属于全局配置，不能在规则内覆盖。
- 只有第一条命中的启用规则生效；规则级配置只作用于该规则匹配到的函数，不会合并多条规则。
- 只有存在需要不透明谓词的站点时才会编译并链接谓词桩；纯语义双胞胎站点无需谓词桩。谓词桩由 `rs2ir` 在 Pass 运行期编译，需要匹配的 Rust 工具链（触发 `-Z build-std` 回退时还需 `rust-src`）。生成 / 链接失败会记录错误并放弃本次改写。
- 候选边按随机顺序处理；站点被概率选中后完整改写，但受 `max_added_blocks` 预算约束，预算不足以预留站点时跳过该站点并记录日志。调试日志另输出每函数真实块统计（命中 / 512 块门控拦截 / 模拟预算耗尽 / 回退克隆）。
- 与 `bbs` 常成对使用：仅显式列出 `basic_block_split` 的规则会把函数“指定给其他 Pass”，导致 `cfe` 跳过该函数；请在规则中同时列出两个 Pass 键或使用通配规则。

## 条件分支 / switch / invoke 的 trampoline 改写

- 条件分支 `br i1 %c, label %T, label %F`：为 `T` / `F` 各创建一个 `__llvm_cfe_blk*` trampoline 块（含守卫分支），原条件分支两个后继改指向对应 trampoline；随后把 `T` / `F` 中 PHI 的 incoming 前驱从原块替换为对应 trampoline（保留 incoming 值）。条件分支两个目标相同或任一目标为 EH pad / funclet 时跳过。
- `switch`：对出现次数为 1 且目标合法的后继随机打乱顺序后全部创建 trampoline，并原地改写 switch 对应后继（保留条件、default、全部 case 值与分支权重元数据）；目标块 PHI 前驱同步替换。重复 case 目标保持直连。
- `invoke`：将正常目标改指向新的 trampoline（`unwind` 目标不变），并替换正常目标块中 PHI 的 incoming 前驱；守卫谓词调用显式附加 `nounwind`，避免在 invoke 正常路径引入新的异常边。
- 每个被处理的站点会为所有选中的 trampoline 目标创建对应守卫，不会留下未被守卫的半成品 trampoline；trampoline 与克隆垃圾块受函数级总块数上限截断（见上表，在站点之间检查，已选中站点整体完成）。

- WinEH funclet 按块处理，不会导致整函数跳过：`catchpad` / `cleanuppad` / `catchswitch` 等 pad 入口块不作为边源，funclet 区域内的普通块照常处理；funclet 内新增的谓词调用自动携带指向本 funclet pad 的 `"funclet"` operand bundle，假边目标被限制在同一 funclet 区域（或无 funclet 的普通区域），禁止跨 funclet 假边；插入新块后会重建 funclet 归属映射。`catchret` 延续块继承 catchswitch 的 parent pad，`cleanupret` 延续块继承 cleanuppad 的 parent pad；parent 为 `token none` 时与普通根块一样无色。

## 语义双胞胎分支（`twin_pct`）

命中 `twin_pct` 的无条件 `br` 不生成不透明谓词守卫，而是改写为运行期可变的分支：

- 在源块读取函数级 volatile state 的最低位作为运行期条件，并翻转 state；
- 条件一侧直接跳往真实后继，另一侧进入 `__llvm_cfe_blk*` 前缀的 twin 块（后缀含 `_tw`）；
- twin 块在函数存在可克隆的纯计算指令池时从池中克隆 2~5 条安全运算（不含内存/调用/原子等副作用），指令池为空时仅执行状态更新；纯计算池中的指针操作数（如 `ptrtoint` / `bitcast`）使用函数 scratch 全局量合成，随后更新 volatile state 并跳往真实后继；
- 目标块 PHI 为 twin 新前驱复制原 `prev` 的 incoming 值；
- 由于运行期条件随 state 翻转，两条路径都可能在不同调用中实际执行，用于对抗只看单次动态 trace；纯 twin 模式不链接不透明谓词桩。

## 垃圾块克隆与守卫不变量

- 守卫谓词按 `t_*` / `f_*` 计算族与 `n` 翻转参数分成恒真、恒假两类（每个强度层级均同时具备两类候选）。每条守卫边先 50/50 随机选择极性，再在该极性候选内随机抽取谓词：恒真谓词生成 `br cond, real_next, bogus`（cond 恒 true），恒假谓词生成 `br cond, bogus, real_next`（cond 恒 false），假目标始终位于谓词实际取值之外且在运行期不可达。
- 垃圾块克隆池允许：整数/浮点运算与比较转换、`load` / `store` / `atomicrmw` / `cmpxchg` / `fence` 等内存副作用指令，以及直接非 intrinsic 调用（跳过内联汇编、operand bundle、变参与非 C 调用约定调用，跳过带 `inalloca` / `swifterror` / `preallocated` / `sret` / `byval` / `byref` / `nest` / `returned` / `inreg` / `swiftself` / `swiftasync` 等 ABI 敏感参数属性或超过 scratch 对齐要求的 `align` 属性的调用，以及 `naked` / `returns_twice` / `noreturn` 目标或调用点属性；允许克隆直接调用时清除其 tail / musttail 标记；宿主函数含 token 指令时跳过调用克隆）。
- 每个改写函数使用独立随机命名的内部 state 全局量（`v*`，以 atomic monotonic + volatile 读写，避免同函数多线程并发调用时的数据竞争）与按需创建的私有 scratch 缓冲区（`w*`，4096 字节、64 字节对齐）；普通克隆池或 twin 纯计算池中存在需要合成的指针操作数（如 `ptrtoint` / `bitcast` / `load` / `store` 的指针、调用指针实参等）时创建，调用指令的被调函数指针操作数不计入（克隆时原样保留）；被改写函数原有的 `readnone` / `readonly` / `memory(...)` / `argmemonly` / `speculatable` 等与注入访问矛盾的函数属性会被移除；克隆操作数全部重新合成，整数从局部值或随机常量选取，浮点使用有限常量，定长向量按元素类型合成 splat 向量；可扩展向量不支持克隆，聚合类型仅在 `OperandRole::Any` 使用零常量；除/取模使用非零除数（向量逐 lane splat），移位量限制在位宽内，浮点除/取模分母取非零常量，浮点转整数取 `0.0`，避免在垃圾块或 twin 块中产生 UB/poison。
- 克隆指令会清除 `nsw` / `nuw` / `exact` / `disjoint` / `samesign` / `nneg` / fast-math 等可能被任意操作数违反的标志，并剥离指令 metadata 与调试位置。
- 目标块含 PHI 时，克隆假块/真实块假边作为新前驱会为 PHI 按后继边数补入对应 incoming（`undef`，运行期不会抵达该路径），确保 IR 合法。
- 假块簇（内部 rich 档位）默认生成带多出口的随机子图：中间假块总是保留通往下一假块的路径，并以一定概率附带指向真实后继的出口；末尾假块至少包含真实后继与第二个不同目标（额外真实块、guard 源块回边或指向首假块的局部假环），绝不生成双目标相同或所有 case 指向同一目标的退化终结符。
- 假块终结符完成后统一按实际后继边数同步所有目标块的 PHI incoming，支持 condbr/switch 同目标多边与回边。
- `real_block_pct > 0` 时，假分支以该概率尝试改用同函数内的**原始真实基本块**作为目标：候选须非入口、非当前源块/真实后继、可达、非 token/EH pad 块、与源块处于同一 funclet 区域且终结符不是 `unreachable`；允许含 PHI 的目标块（补 `undef` incoming）。候选按循环头、多前驱汇合块、含 PHI 块加权选择：目标已支配源块（回边）或边已存在时直接接受，不模拟也不消耗尝试次数；其余候选按当前 CFG 模拟新增 `from -> target` 边并重算支配集，校验所有可达块的 SSA 操作数与 PHI incoming 支配关系仍成立（扫描跳过 CFE 自生成的 `__llvm_cfe_blk*` 内部指令）；其中 `invoke` 结果只在正常边上可用，按正常边的边支配关系校验（避免从 unwind 路径进入使用 `invoke` 结果的普通块）。单次搜索最多随机尝试 8 个候选；仅按**原始真实块数**判断 512 块门控（改写新增的假块不计入），超过时禁用真实块假边模拟与假回边模拟，直接回退到克隆垃圾块；函数内支配快照会缓存复用（真实边插入后以及垃圾块终结符落地后失效，不单靠块数判断），单函数累计全量 SSA 支配模拟次数上限为 4096，耗尽后同样回退。命中后不生成克隆垃圾块。
- 真实块命中时不生成垃圾块；未命中时每个受守卫边生成 `1..=3` 个克隆垃圾块；新增块受上表 `max_added_blocks` 预算约束，预算不足以预留站点时跳过该站点并记录日志。未命中任何函数（`eligible` 为空）时不链接谓词桩、不创建函数级 state / scratch 全局量，直接返回 `PreservedAnalyses::All`；若存在候选函数但 `max_added_blocks = 0` 或所有站点因预算/形态被跳过，函数级 state / scratch 全局量仍会在改写前创建，此时返回 `PreservedAnalyses::None`；一旦发生任何模块修改则返回 `PreservedAnalyses::None`。
- 不透明谓词桩链接后立即重命名为无共享语义的随机内部符号（`q<hex>_<idx>`），避免 `_llvm_pred_*` 等语义名出现在 IR / 符号表中。
- 每个守卫的状态混合模板随机化（`xor` / `add` / `mul` / 复合运算、零扩展或符号扩展、额外 64 位混合），并随机选择谓词真值取反与分支标签顺序，避免全模块共享完全相同的 `load → xor → zext → call → icmp → br` 模式。

## 限制与注意

- 新增块数受上表 `max_added_blocks`（默认 `384`）约束；默认五个边类型概率均为 `70`、`real_block_pct = 75`，启用后代码体积与编译开销会明显上升；需要控制规模时可降低各概率或通过 `target_func` / `skip_total_blocks` / `max_added_blocks` 限制作用范围。
- 谓词桩由 `rs2ir` 在首次需要改写时编译并缓存；生成/链接失败会记录错误、放弃本次改写并保守返回 `PreservedAnalyses::None`。
- 垃圾块的副作用内容依赖“谓词恒真/恒假与分支标签顺序严格对应”这一不变量避免在运行期执行；修改谓词桩极性、极性选择或分支标签顺序时必须同步更新守卫方向断言测试与副作用回归测试。
- 改写涉及函数控制流图时必须返回 `PreservedAnalyses::None`；实现位于 `src/passes/control_flow_entanglement.rs` 与 `src/utils/ir_utils/entangle.rs`，测试见 `tests/passes/control_flow_entanglement/`。
