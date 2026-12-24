# 配置参考

## 配置文件查找顺序

插件按以下顺序查找配置：

1. 环境变量 `OLLVM_CONFIG` 指向的文件；
2. 当前工作目录下的 `ollvm.toml`；
3. 都没有时使用内置默认值。

显式配置读取失败（`OLLVM_CONFIG` 文件不存在或读取错误）时输出 warning 级日志（仅文件名与错误类型）；TOML 解析失败时输出 error 级日志（包含配置文件路径、首个错误行的行号 / 列号与内容摘要）。两种情况都直接回退内置默认配置，不尝试当前目录的 `ollvm.toml`。配置在插件进程内通过 `LazyLock` 只加载一次，并依次调用各模块的 `finalize()` 做校验与归一。

所有配置结构体（顶层 `OllvmConfig`、各 Pass 配置段、`[[target_func.rules]]` 与各规则条目）均启用 `deny_unknown_fields`：出现未知字段时整份配置在 TOML 解析阶段即被拒绝并回退内置默认配置，不会静默忽略拼写错误或已移除字段。一般配置告警日志仅输出文件名、规则名 / 索引、长度与脱敏摘要，不回显完整路径、正则表达式或 Base64 原值；只有配置文件解析失败（error 级）会输出配置文件路径及首个错误行的行号 / 列号与内容摘要，便于直接定位问题。

完整示例配置见仓库根目录的 [`ollvm.toml`](../ollvm.toml)。

> [!NOTE]
> 本项目**不追求也不保证可复现构建**：各 Pass 在编译期使用运行期随机数进行多态随机化，当前也不提供 `seed` 等可复现性配置项；相同源码、配置与工具链的多次构建可能生成不同的 LLVM IR 与二进制产物。

## 顶层配置结构

| 配置段 | 用途 | 详细说明 |
|---|---|---|
| `[rust_toolchain]` | rs2ir 编译运行期桩使用的 Rust 工具链与分配器策略 | 本页下方 |
| `[[target_func.rules]]` | 跨 Pass 选函数 / 选符号规则引擎 | 本页下方 |
| `[remove_leak]` | 字符串敏感信息擦除 | [passes/remove_leak.md](passes/remove_leak.md) |
| `[rust_remove_panic]` | panic 函数与调用点移除 | [passes/rust_remove_panic.md](passes/rust_remove_panic.md) |
| `[slice_obfuscation]` | 常量数组混淆 | [passes/slice_obfuscation.md](passes/slice_obfuscation.md) |
| `[resolve_declare]` | 零导入动态符号解析 | [passes/resolve_declare.md](passes/resolve_declare.md) |
| `[basic_block_split]` | 纯基本块切分（留下无条件 `br`） | [passes/basic_block_split.md](passes/basic_block_split.md) |
| `[control_flow_entanglement]` | 为无条件/条件/`switch`/`invoke` 边生成不透明谓词守卫、真实块假边与运行期 twin 分支 | [passes/control_flow_entanglement.md](passes/control_flow_entanglement.md) |
| `[control_flow_flattening]` | PRNG 控制流平坦化 | [passes/control_flow_flattening.md](passes/control_flow_flattening.md) |
| `[anti_disassembly]` | 反反汇编模板注入（支持 x86 / x86_64 / AArch64） | [passes/anti_disassembly.md](passes/anti_disassembly.md) |
| `[mixed_boolean_arithmetic]` | 纯 MBA 指令替换（整数标量 / SIMD 向量） | [passes/mixed_boolean_arithmetic.md](passes/mixed_boolean_arithmetic.md) |
| `[affine_encoding]` | 模 `2^n` 仿射编码运算替换 | [passes/affine_encoding.md](passes/affine_encoding.md) |

### `[rust_toolchain]`

```toml
[rust_toolchain]
toolchain = "stable"                # 必须与启用的 llvm* 特性主版本匹配
target = "x86_64-unknown-linux-gnu" # 可选，目标三元组
target_dir = "/tmp/albedollvm"      # 必须是绝对路径，别名 build_dir
allocator = "talc"                  # talc | libc | std，默认 talc
talc_heap_size = 4194304            # 4096..=1 GiB，别名 heap_size
```

| 字段 | 默认值 | 说明 |
|---|---|---|
| `toolchain` | `"stable"` | 允许首尾空白与单个前导 `+` 并在校验前剥离；其余须为安全字符集 `[A-Za-z0-9._-]`（1~64 字节，剥离后首字符不得为 `-` / `.`，末字符不得为 `.`，并直接拒绝 `.` 与 `..`）；常见的 `stable` / `beta` / `nightly[-YYYY-MM-DD]` / `X.Y[.Z]` 与自定义工具链名（如 `my-toolchain`）均可，是否存在由 rustup 运行期裁决；空、纯空白或无效值（含 `++...`）告警并回退 `stable` |
| `target` | 无 | 可选目标三元组（2~4 段，每段以字母开头）；架构段允许 `.`（如 `thumbv8m.main-none-eabi`），但整体 `.` / `..` 段与路径分隔符仍被拒绝；空值视为未设置；交叉编译时必须与 Cargo `--target` 一致 |
| `target_dir` | 临时目录下 `albedollvm/target_YYYY_MM_DD` | 必须是当前宿主平台支持的绝对路径（非 Windows 宿主仅接受 POSIX 绝对路径；Windows 宿主额外接受盘符与 UNC 路径），不得包含 NUL、空段或 `.` / `..` 段；空格、非 ASCII 与 `+` / `@` 等普通字符允许；非 Windows 宿主上的 Windows 盘符 / UNC 路径会被拒绝并回退默认目录；别名 `build_dir` |
| `allocator` | `"talc"` | `"talc"` / `"libc"` / `"std"`；用于运行期桩生成的临时工程（`talc` / `libc` 为 no_std 工程） |
| `talc_heap_size` | `4194304`（4 MiB） | `talc` 静态堆大小，合法范围 `4096` ~ `1073741824` 字节；别名 `heap_size` |

`target_dir` 下的 `target_cache` 会被复用于 rs2ir 生成的临时工程；分配器变化会切换 `Cargo.lock` 缓存标签（`Cargo.lock.<allocator>.cache`），`mem_builtins` 缓存按工具链 + 目标隔离，其余临时工程共享同一 target 缓存目录（由 Cargo 自身指纹处理工具链变化）。默认临时目录的回退值同样通过 `is_valid_target_dir` 校验，避免产生相对路径或含非法字符的目录。

交叉编译到 Windows 时：`target` 必须显式写为目标三元组（如 `x86_64-pc-windows-gnu`）并与 `cargo --target` 一致；`toolchain` 的 LLVM 主版本必须与插件特性一致；在 Unix / WSL 上 `target_dir` 必须是 POSIX 绝对路径，不能使用 Windows 盘符或 UNC 路径。完整步骤见 [Windows 交叉编译指南](cross-compile-windows.md)。

### `[[target_func.rules]]`

用于显式选择或排除函数 / 符号；`passes` 是以 Pass 名为键的表，值为对应 Pass 的专有覆盖配置。未设置 `passes` 或 `passes = {}` 表示全部 Pass 通配。

```toml
[[target_func.rules]]
func = "mix64"
path = ["demo"]
passes = {
    resolve_declare = { level = 3 },
    basic_block_split = { max_added_blocks = 50 },
    control_flow_entanglement = { pred_level = "mixed" },
}
exclude = false

[[target_func.rules]]
func = "VirtualProtect"
scope = "import"
passes = { resolve_declare = { level = 3 } }

[[target_func.rules]]
path = ["lib_unknown", "core"]
# 省略 passes 或 passes = {} 表示全部 Pass 通配
```

> **BREAKING（相对 `0.1.1-rc3`）**：旧的 `passes = ["resolve_declare"]` / `pass = "resolve_declare"` 字符串或数组语法以及顶层 `level` 字段已移除，必须迁移为上述 map 语法。

#### `passes` 子表写法与规则归属

除了内联表，也可以使用 TOML 子表写法，两者语义等价：

```toml
[[target_func.rules]]
func = "mix64"
path = ["demo"]
exclude = false

[target_func.rules.passes.resolve_declare]
level = 3

[target_func.rules.passes.control_flow_entanglement]
pred_level = "mixed"
```

`[target_func.rules.passes.<PassName>]` 是 TOML 数组表 `[[target_func.rules]]` 的子表：

- 它会自动挂载到**最近一次声明的 `[[target_func.rules]]` 元素**下；空行、注释不会改变归属。
- 连续多个 `[target_func.rules.passes....]` 子表都会归入同一条规则；只有出现新的 `[[target_func.rules]]` 后，后续子表才会挂载到新规则。
- 为便于阅读，建议把子表紧邻放在所属的 `[[target_func.rules]]` 之后、下一条 `[[target_func.rules]]` 之前。
- 在第一条 `[[target_func.rules]]` 之前出现 `[target_func.rules.passes....]` 会导致 TOML 解析失败。
- 同一条规则内不要同时使用内联 `passes = { ... }` 和 `[target_func.rules.passes....]` 子表：TOML 禁止向已定义的内联表追加子表，会解析失败；任选一种写法即可。
- `exclude = true` 的规则仍会解析并校验其 `passes` 配置，但专有配置值不会生效（该规则只负责排除）；排除规则使用空表即可，例如 `passes = { basic_block_split = {} }`。

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `func` | 可选字符串 | 无 | 目标函数 / 符号名；不填则匹配 `path` 下所有函数 |
| `path` | 字符串或数组 | `[]` | 模块 / 命名空间 / 类型路径段列表 |
| `passes` | Pass 名 → 专有配置表 | `{}` | 生效 Pass 及其覆盖配置（别名 `pass`）；为空表示全部 Pass 通配 |
| `exclude` | `bool` | `false` | 排除规则；命中后优先于启用规则 |
| `scope` | 字符串 | `"any"` | `any` / `import`（别名 `imports`、`external`）/ `definition`（别名 `declaration`、`def`、`defined`）/ `unspecified`（别名 `unknown`、`plain`，仅匹配无导入 / 定义上下文的普通符号） |

`passes` 的键统一使用 snake_case（更早已发布版本如 `0.1.1-rc3` 中的 `BasicBlockSplit` 等 PascalCase 写法已不接受），与 `ModulePass::name()` / 日志展示用的 PascalCase `PASS_NAME` 解耦（例如规则键 `resolve_declare` 对应日志标签 `ResolveDeclare`，`basic_block_split` 对应 `BasicBlockSplit`，`control_flow_entanglement` 对应 `ControlFlowEntanglement`，`anti_disassembly` 对应 `AntiDisassembly`）；当前仅支持以下键：

| Pass 键 | 专有覆盖字段 |
|---|---|
| `resolve_declare` | `level: Option<u8>`：覆盖规则等级 `0..=3`，越界在 `finalize()` 中截断为 `3`；未设置时回退 `[resolve_declare].other_level` |
| `basic_block_split` | 见下方规则覆盖字段表；空表 `{}` 表示显式启用但完全继承 `[basic_block_split]` |
| `control_flow_entanglement` | 见下方规则覆盖字段表；空表 `{}` 表示显式启用但完全继承 `[control_flow_entanglement]` |
| `control_flow_flattening` | `skip_total_blocks`、`max_native_switch_cases`、`max_total_switch_cases`、`max_fix_stack_iters`、`decoy_cases_pct`、`dispatch`（均为可选覆盖；未设置继承 `[control_flow_flattening]`，详见 [control_flow_flattening.md](passes/control_flow_flattening.md)） |
| `anti_disassembly` | `insert_count_max`、`insert_pct`、`asm_count`、`asm_garbage`（均为可选覆盖；未设置继承 `[anti_disassembly]`，`entry_required` 仅属于全局配置，详见 [anti_disassembly.md](passes/anti_disassembly.md)） |
| `mixed_boolean_arithmetic` | `skip_total_insts`、`max_replaced_insts`、`inst_pct`、`simd_enabled`、`poison_refinement_enabled`（均为可选覆盖；未设置继承 `[mixed_boolean_arithmetic]`，详见 [mixed_boolean_arithmetic.md](passes/mixed_boolean_arithmetic.md)） |
| `affine_encoding` | `skip_total_insts`、`max_replaced_insts`、`encode_pct`、`rekey_pct`、`poison_refinement_enabled`（均为可选覆盖；未设置继承 `[affine_encoding]`，详见 [affine_encoding.md](passes/affine_encoding.md)） |
| `rust_remove_panic` | `mode`、`exit_code`（均为可选覆盖；未设置继承 `[rust_remove_panic]`，详见 [rust_remove_panic.md](passes/rust_remove_panic.md)） |

`basic_block_split` 规则可覆盖字段（未设置字段继承全局 `[basic_block_split]`）：

| 字段 | 类型 | 说明 |
|---|---|---|
| `max_added_blocks` | `Option<usize>` | 单函数新增切分子块预算硬上限；`0` 表示不切分 |
| `split_pct` | `Option<u8>` | 单函数目标新增块预算利用率（0..=100，越界截断）；`0` 表示不切分 |
| `skip_total_blocks` | `Option<usize>` | 匹配函数原始基本块数上限；超过则整函数跳过，`0` 表示无上限 |

`control_flow_entanglement` 规则可覆盖字段（未设置字段继承全局 `[control_flow_entanglement]`）：

| 字段 | 类型 | 说明 |
|---|---|---|
| `skip_total_blocks` | `Option<usize>` | 匹配函数原始基本块数上限；超过则整函数跳过，`0` 表示无上限 |
| `max_added_blocks` | `Option<usize>` | 单函数新增块预算硬上限（trampoline、twin 与克隆垃圾块）；`0` 表示不处理站点 |
| `uncond_pct` | `Option<u8>` | 无条件 `br` 参与普通谓词守卫的概率（0..=100，越界截断） |
| `pred_level` | `Option<"fast" / "medium" / "heavy" / "mixed">` | 不透明谓词强度层级 |
| `real_block_pct` | `Option<u8>` | 假分支改用随机真实块作为目标的概率（0..=100，越界截断；未命中回退生成垃圾块） |
| `cond_br_pct` | `Option<u8>` | 条件分支 `br i1` 参与 trampoline 纠缠的概率（0..=100，越界截断） |
| `switch_pct` | `Option<u8>` | `switch` 目标 trampoline 纠缠的概率（0..=100，越界截断） |
| `invoke_pct` | `Option<u8>` | `invoke` 正常边 trampoline 纠缠的概率（0..=100，越界截断） |
| `twin_pct` | `Option<u8>` | 无条件边改写为运行期语义双胞胎分支的概率（0..=100，越界截断） |

`[basic_block_split]` 的 `enabled` 与 `other_pct` 是 Pass 级/未命中规则时的全局字段，不能写入 `basic_block_split` 规则表；`[control_flow_entanglement]`、`[control_flow_flattening]`、`[anti_disassembly]`（含 `entry_required`）、`[mixed_boolean_arithmetic]`、`[affine_encoding]` 与 `[rust_remove_panic]` 的 `enabled` / `other_pct`（`rust_remove_panic` 仅 `enabled`）以及 `[resolve_declare]` 的 `enabled` / `other_pct` / `other_level` 同样不能写入各自规则表。

> `bbs` 与 `cfe` 是两个独立 Pass：`passes = { basic_block_split = {...} }` 只把函数显式分配给 `bbs`，会让 `cfe` 认为函数已被指定给其他 Pass 而跳过；需要同时生效时请在同一规则中同时列出两个键（或使用空 `passes` 通配规则）。推荐 `-C passes=bbs,cfe`。

匹配与决策语义：

- `passes` 中的 Pass 名统一使用 snake_case 规则键；未知 Pass 键会在解析阶段报错；
- `exclude = true` 的排除规则优先级高于启用规则；
- 否则取第一条命中的启用规则；显式指定给其他 Pass 的符号会让当前 Pass 跳过；若首个命中的启用规则是全 Pass 通配、而后面的规则显式列出了当前 Pass，插件会告警提示后者不会生效（请把专用规则前置或合并规则）；
- 同一规则中可同时列出多个 Pass，各 Pass 只读取自己的专有配置；
- 未命中任何规则时返回 `Abstain`，交由 Pass 自身的 `other_pct` 概率参数决定；
- `func` 与 `path` 均为空的规则会在 `finalize()` 中被忽略；`func` 与 `path` 各段在 `finalize()` 中做首尾空白裁剪，裁剪后为空的项会告警并丢弃（规则因此无目标的按空规则忽略）；Pass 专有配置按各自规则在 `finalize()` 中校验与截断。

### Pass 关键配置字段

各 Pass 的完整字段与行为见对应 `docs/passes/<pass>.md`；此处汇总默认值，便于与 `ollvm.toml` 对照：

| 配置段 | 字段 | 默认值 | 说明 |
|---|---|---|---|
| `[resolve_declare]` | `whitelist` | `"strict"` | 系统库白名单强制程度：`strict` / `extra` / `off`；`deny-exact.txt` / `deny-prefixes.txt` 中的符号（如 `__dso_handle`、`_start`）始终硬拒绝，优先于白名单命中与 `off` / `extra` 显式规则 |
| `[resolve_declare]` | `resolve_dso_local` | `false` | 是否解析 `dso_local` 外部声明 |
| `[resolve_declare]` | `resolve_delay_load` | `false` | 是否解析 COFF delayed-load 槽（`__imp_load_*`） |
| `[rust_remove_panic]` | `redirect_indirect` | `false` | 把保留的 panic 声明的间接引用重定向到内部终止桩 |
| `[affine_encoding]` | `poison_refinement_enabled` | `false` | 是否允许合法的 poison refinement（丢弃 `nsw` / `nuw` / `samesign`） |
| `[control_flow_flattening]` | `max_total_switch_cases` | `4096` | 函数内全部原生 switch 的 case 总数上限；`0` 表示无上限 |
| `[control_flow_entanglement]` | `max_added_blocks` | `384` | 单函数新增块预算硬上限；`0` 表示不处理站点 |
| `[slice_obfuscation]` | `max_bytes` | `4096` | 单个常量参与混淆的最大字节数；`0` 表示不限制 |
| `[slice_obfuscation]` | `other_pct_wide` | `0` | 16/32/64/128-bit 元素的未命中抽样概率；`0` 仅抽样 8-bit |
| `[anti_disassembly]` | `entry_required` | `true` | 入口块不满足注入条件时是否跳过整函数 |

`[[slice_obfuscation.rules]]` 的 `max_bytes` 可覆盖全局值（`0` 表示该规则不限制）。

> `skip_total_blocks` 的 `0` 在 `[basic_block_split]`、`[control_flow_entanglement]`、`[control_flow_flattening]`（及规则覆盖）中表示「无上限」；而 `[mixed_boolean_arithmetic]` / `[affine_encoding]` 的 `skip_total_insts = 0` 仍表示「跳过所有非空函数」，两者语义不同。

## 配置编写规范（贡献者）

配置结构体需使用 `#[serde(default)]` 并手写 `impl Default`，统一加 `deny_unknown_fields` 拒绝未知字段；校验与归一放在 `finalize()` 中（只告警并就地修正，禁止 panic）。完整规范见 [CONTRIBUTING.md](../CONTRIBUTING.md) §4.1。

- 数值字段（`u8` / `usize` 及其可选规则覆盖字段）反序列化时接受越界或负数值并饱和截断，随后由各配置段 `finalize()` 继续归一（如百分比截断至 `0..=100`）；只有语法或类型错误（如字符串写在整数字段）才会触发整份配置回退默认值。
- 反序列化阶段的数值归一：`u8` / `usize` 负值会告警并只说明「按 `0` 处理」（`0` 的具体含义由字段文档决定，例如 `skip_total_blocks = 0` 在 BBS / CFE / CFF 表示无上限，而 `skip_total_insts = 0` 表示跳过所有非空函数，`max_added_blocks = 0` 表示不处理站点）；`Option<u8>` 负值按 `0` 处理，`Option<usize>` 负值告警并回退为未设置（继承全局默认）。
