# ResolveDeclare (`rd`)

将外部函数 / 全局数据导入改写为零导入的动态符号解析桩：在运行期通过 `lib-unknown` 按名称解析系统库符号，不依赖静态导入表。支持 PHI、`ConstantExpr`、COFF `__imp_*` 导入槽与 EH funclet。

## 配置

```toml
[resolve_declare]
enabled = true
other_level = 1
other_pct = 100
stub_mem_builtins = false
resolve_math_intrinsics = false
whitelist = "strict"      # strict | extra | off
resolve_dso_local = false
resolve_delay_load = false
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_level` | `u8` | `1` | 未命中 `target_func` 规则时的默认混淆等级：`0` = `obfstr`，`1..=3` = `obfstr2`，越界截断 |
| `other_pct` | `u8` | `100` | 未命中 `target_func` 规则时的默认抽样概率，越界截断至 `100` |
| `stub_mem_builtins` | `bool` | `false` | 将工具链 `rust-src` 中的 `compiler_builtins::mem` 编译为 LLVM IR，作为 hidden weak 定义注入每个 CGU（Windows 目标不启用；若模块已定义 `memcpy` / `memmove` / `memset` / `memcmp` / `bcmp` / `strlen` 任一符号则跳过注入）；需要匹配 LLVM 主版本并安装 `rust-src` 的工具链（stable 工具链亦可） |
| `resolve_math_intrinsics` | `bool` | `false` | 将 `llvm.pow` 等数学内建提升为普通 `libm` 动态解析导入（仅当对应 libm 导出名位于目标平台白名单时才提升） |
| `whitelist` | `"strict"` / `"extra"` / `"off"` | `"strict"` | 系统库白名单强制程度：`strict` 必须命中白名单；`extra` 允许显式列出 `resolve_declare` 的 `target_func` 规则放行；`off` 关闭白名单闸门（仍拦截 Mangled 声明）。`deny-exact.txt` / `deny-prefixes.txt` 的精确名与前缀硬拒绝，优先于 `off`、`extra` 显式规则与白名单命中 |
| `resolve_dso_local` | `bool` | `false` | 是否解析 `dso_local` 外部声明；默认跳过（预期由当前链接单元静态解析） |
| `resolve_delay_load` | `bool` | `false` | 是否解析 COFF delayed-load 槽（`__imp_load_*`）；默认跳过并由目标 DLL 的延迟加载助手维护 |

`target_func` 规则中可用的专有覆盖：`level`（同 `other_level` 语义）。`whitelist = "extra"` 时，显式列出 `resolve_declare` 的规则同时构成白名单放行。


## 符号归一化

- 先剥离 `\x01` 前缀、LLVM 优化后缀（`.llvm.*`、`.cold`、`.part.*` 等）与 `switch.table.` 前缀。
- **Mach-O**：IR 符号名即 `dlsym` 使用的逻辑名，不剥离前导 `_`；`_exit`、`__cxa_atexit`、`exit`、`malloc` 等保持原名参与白名单校验，避免把 `_exit` 错解析为 `exit` 或把 `__cxa_atexit` 错解析为 `_cxa_atexit`。
- **COFF**：32 位 COFF 的 cdecl / stdcall 对象符号可剥离一个前导 `_`（MSVC `?` 修饰名保持原样），并保留原始修饰名作为 `alt_name()` 供白名单与运行期解析回退；`__imp_` / `_imp_`（普通导入槽）与 `__imp_load_` / `_imp_load_`（延迟加载槽）前缀仅对 COFF 识别与剥离。
- **ELF**：默认版本尾缀 `foo@@VER` 归一化为 `foo`（完整版本名保留在 `alt_name()`）；非默认版本 `foo@VER` **不**截断为 `foo`，保留原名进入白名单校验（通常因版本节点不在白名单中而保持原导入）。
- 其他目标（含 ELF / Mach-O）上字面名为 `__imp_foo` 的符号按普通符号处理，不会被误判为导入指针槽。

## 符号选择顺序

1. 跳过空名、`llvm.*` / `_llvm_*` / `__llvm_*` 内部符号，以及延迟加载槽（`__imp_load_*` 等，仅 COFF 语义；`resolve_delay_load = true` 时放行）。
2. **系统库白名单入口闸门**：动态符号名必须位于目标平台（ELF / Mach-O / COFF）白名单中；32 位 COFF 允许用 `alt_name()`（如 `_foo@12`）回退匹配。未命中白名单的声明保持原导入，并计入拦截统计。该闸门在文本解析之前执行，避免对大量非白名单 mangled 声明触发全模块 SlotTracker。`whitelist = "extra"` 时，显式列出 `resolve_declare` 的 `target_func` 规则可放行；`whitelist = "off"` 时关闭白名单闸门。精确名或前缀命中 `deny-exact.txt` / `deny-prefixes.txt`（如 `__dso_handle`、`_start`）时一律保持原声明，优先于白名单命中、`off` 与 `extra` 显式规则。
3. 以规则键 `resolve_declare` 查询 `target_func`（日志展示使用 `PASS_NAME = "ResolveDeclare"`）：
   - 命中 `exclude = true` 规则 → 跳过；
   - 命中启用规则 → 使用 `passes.resolve_declare.level`（未指定则回退 Pass 的 `other_level`）；可写内联表 `passes = { resolve_declare = { level = 3 } }`，也可在对应 `[[target_func.rules]]` 后写子表 `[target_func.rules.passes.resolve_declare]` + `level = 3`；
   - 命中仅指定给其他 Pass 的规则 → 本 Pass 跳过；
   - 未命中任何规则（`Abstain`）→ 按 `other_pct` 抽样，未抽中则跳过。
4. 形态过滤：跳过 Mangled 声明（非 C ABI 符号），跳过 `dso_local` 外部声明（除非 `resolve_dso_local = true`），以及 `hidden` / `protected` 可见性声明。
5. 计算最终等级 `effective_level(rule_level)`，并截断到 `0..=3`。

## 平台矩阵

| 目标 | 导入形态 | 状态 |
|---|---|---|
| ELF（Linux / BSD / Android） | 普通函数 / 全局数据 | 支持；白名单为 `elf.symbols` |
| Mach-O（macOS / iOS） | 普通函数 / 全局数据，符号名即 `dlsym` 逻辑名 | 支持；白名单为 `macho.symbols` |
| COFF（Windows，x86_64 / aarch64；另含 Cygwin / UEFI 等 PE 目标） | 普通函数、`__imp_*` 导入指针槽 | 支持；白名单为 `coff.symbols` |
| COFF（Windows，x86） | 额外支持 `_foo` / `_foo@12` 修饰名回退 | 支持；`alt_name()` 参与白名单 |
| WebAssembly | - | 入口早退：没有 `dlsym` / `GetProcAddress` 语义，模块保持原样 |
| 未声明三元组 | - | 按未知目标继续（白名单查询取 ELF / Mach-O / COFF 并集），日志提示 |

`stub_mem_builtins` 目前在 Windows 目标上不注入 `compiler_builtins::mem`。

因此仅存在于静态归档、自定义库、TLS 或 Mangled 声明中的符号不会被改写。白名单内容取决于各平台资产实际扫描到的系统库：当前 ELF 资产包含 `ZSTD_*` / `BZ2_*`，但不含 `sqlite3_*`；Mach-O / COFF 资产包含 `sqlite3_*`。因此仅当目标平台的系统库白名单资产收录了对应导出时，这些库的符号才会被放行。

## 改写方式与失败处理

- 非变参强符号函数且无 Comdat / section / 受限属性时，优先原地改写为 `define internal` 跳板，调用点无需改动；跳板直接 tail call 解析结果。
- 无法走跳板的目标（全局变量、变参 / 弱符号等）走指令级替换路径：在首个非 PHI 位置插入解析调用并替换引用。
- COFF `__imp_*` / `__imp_load_*` 导入指针槽仅在直接 `load ptr, ptr @slot` 形态下整体替换为解析桩返回值；其他非 load 使用（如 `ptrtoint`、函数实参）会保留原声明且不插入块顶解析调用，避免产生死调用或错误语义。
- 动态解析失败语义由解析桩按外部声明的 LLVM 语义统一决定：
  - 普通未定义 / `dllimport` 强导入（`External` / `DLLImport` / `dllimport` storage）：解析桩输出诊断（stderr）并执行目标平台 trap，绝不把空指针返回给调用方，等价于原加载期/链接期缺失符号的致命错误；跳板与指令级路径共享同一行为。
  - `extern_weak` 弱导入（`ExternalWeak`）：解析桩返回空指针，不打印、不 trap，保持弱符号可通过 `ptrtoint` / `icmp` 观测存在性的语义；解析结果（包括失败得到的 null）在进程生命周期内缓存。
  - 同一动态符号名同时存在强弱声明时，按「符号名 + 失败策略」拆分为独立解析桩，互不污染。
- 解析桩自身的依赖（函数声明与外部全局声明）、延迟加载槽（`__imp_load_*`）、永久拒绝名单、未命中白名单 / 规则排除 / 抽样未命中的声明保持原静态导入语义，不做改写。
- 模块三元组与 rs2ir 编译目标不一致时输出告警：解析桩按 rs2ir 目标编译，与模块 ABI 不一致会链接失败。
- `__imp_*` 导入指针槽的非 `load` 使用（`ptrtoint`、作为实参等）访问的是槽地址而非符号地址，替换会改变语义，因此保留原声明并输出 debug 日志。
- 改写过程中会剥离可处理的 `ConstantExpr`、处理 PHI 与 EH funclet；仍残留常量级 / 元数据级静态引用的声明会保留，避免非法 IR 或 ThinLTO 崩溃。
- 完成后输出统计日志：原地跳板数、指令级重写引用数、彻底移除的声明数、保留的声明数（包含解析桩自依赖保护、常量级引用及其他无法指令级移除的声明）。
- `PreservedAnalyses` 语义：仅在模块完全未修改时返回 `All`（配置禁用、无待解析声明且未注入 `mem` 桩 / 未提升数学内建、无有效解析桩或桩编译失败且此前无模块改写）；只要发生过任何模块改写（注入 `compiler_builtins::mem`、提升 `llvm.*` 数学内建、成功链接解析桩，或链接失败可能已部分改写），提前返回与正常结束都统一返回 `None`。

## 系统库白名单与零导入

- 白名单按平台保存在 `assets/symbols/elf.symbols` / `macho.symbols` / `coff.symbols`，由 `build.rs` 在构建期用 LZ4 压缩嵌入，首次查询懒解压，检索使用零分配字节行二分查找。解压失败时不会 panic：输出一次告警并降级为空白名单（`strict` 或未被显式规则放行的 `extra` 模式下对应符号保持原导入；`off` 与显式放行的 `extra` 规则仍可继续解析）。
- 白名单机制与资产维护（禁止手改、`cargo xtask symbols check/fetch`）见 [assets/symbols/README.md](../../assets/symbols/README.md)。
- 构建期配合（`mem*` 本地化、libm 解析、CRT 启动符号与自定义 `_start`）见 [zero-import.md](../zero-import.md)。
- 该 Pass 只能改写 Rust CGU 的 LLVM IR；链接进来的 C / C++ 目标文件中的外部调用不在处理范围内。
- 默认解析桩启用 `lib-unknown-sys` 的 `sys-auto-open`，会按需从系统库目录加载未载入模块（如 `libm`）；自动加载会执行目标库构造器 / `DllMain`，对“不改变模块集合”有严格要求时需评估该行为。
