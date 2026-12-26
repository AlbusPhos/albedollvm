# Changelog

本文件记录本项目所有值得关注的变更。

格式基于 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，
版本号遵循 [语义化版本 2.0.0](https://semver.org/lang/zh-CN/)。

> **版本号说明（0.x 阶段）**：在 1.0.0 发布之前，次版本号（`0.MINOR.0`）的变更
> 也可能包含破坏性改动，请留意标注为 **[BREAKING]** 的条目。
>
> **发布基线**：`[BREAKING]` 判定与 `[Unreleased]` 整合均以最近已发布版本（git tag）为基线；
> 未随任一 tag 发布过的新功能 / 新配置 / 新 Pass 的内部迭代请合并为最终态，不按提交堆叠或标注 BREAKING。
> 完整规则见 [CONTRIBUTING.md §2.1](CONTRIBUTING.md#21-强制落点与同步项)。

---

## [Unreleased]

<!-- 仅相对上一已发布 tag 判定 BREAKING；未发布新功能的多次迭代请合并收敛为最终态，勿按提交堆叠 -->

### Added

- 新增 [Windows 交叉编译指南](docs/cross-compile-windows.md)：说明从 Linux / macOS / WSL2 交叉编译到 `x86_64-pc-windows-gnu` 的插件构建、配置、运行方式与已知限制，并同步 README、构建、配置、测试与零导入文档中的平台说明。
- CI 增加 `cargo deny check` 供应链门禁（advisories / bans / licenses / sources）。
- `cargo xtask ci-test-plan` 在无 `[TEST_PASSES]` 的全量计划路径动态校验 `tests/passes/*` 与 `Cargo.toml` 测试注册的一致性。
- `cargo xtask symbols fetch` 新增 `--max-skipped-files`，可按数据源调整允许跳过的文件数上限（默认仍为 64，解析失败始终报错）。
- `[resolve_declare]` 新增 `whitelist`（`strict` / `extra` / `off`，默认 `strict`）、`resolve_dso_local`（默认 `false`）与 `resolve_delay_load`（默认 `false`）配置项。
- `[rust_remove_panic]` 新增 `redirect_indirect`（默认 `false`），并接入 `target_func` 规则键 `rust_remove_panic`（规则级覆盖 `mode` / `exit_code`）；`exit_code` 与规则覆盖值超出 `0..=255` 时告警并截断到该范围。
- `[affine_encoding]` 新增 `poison_refinement_enabled`（默认 `false`，规则可覆盖）；`[control_flow_flattening]` 新增 `max_total_switch_cases`（默认 `4096`，`0` 表示无上限，规则可覆盖）。
- `ControlFlowEntanglement` 按块支持 WinEH funclet（pad 入口块保持原样，普通 funclet 块可纠缠，守卫调用携带 `"funclet"` operand bundle，假边不跨 funclet）。
- `[slice_obfuscation]` 新增 `max_bytes`（默认 `4096`，`0` 表示不限制）、`other_pct_wide`（默认 `0`）与规则级 `max_bytes`；支持浮点元素常量（按同宽整数位模式混淆）与规则级宽元素抽样；`[anti_disassembly]` 新增 `entry_required`（默认 `true`），模板函数按 `(asm_count, asm_garbage)` 规格池化复用，并允许在 funclet 与安全的中间块（含 `indirectbr` / `callbr` 终结符之前）注入。
- `MixedBooleanArithmetic` 新增整数 `select` 候选（展开为 `b ^ ((a ^ b) & sext(c))` 等价式，条件为 `i1` 或 `<N x i1>`；非整数向量与形状不一致的 select 跳过）；`AffineEncoding` 覆盖 `i128` 与定长整数向量（`<N x iT>`，逐 lane 编码），PHI 统一分配 per-PHI 密钥，按块对 EH / `musttail` / operand bundle / 不可达块做边界解码门控。
- `RemoveLeak` 递归擦除嵌套聚合常量与指令内联操作数，并支持按 ASCII 低字节擦除含 NUL 的 16/32/64 位宽字符序列；`ResolveDeclare` 为 thunk 参数复制类型属性（`byval` / `sret` / `byref` / `inreg` / `signext` / `zeroext` 等）并拒绝不安全的 `preallocated` / 变参跳板。

### Changed

- **BREAKING**：`[basic_block_split]`、`[control_flow_entanglement]` 与 `[control_flow_flattening]` 的 `skip_total_blocks`（含 `target_func` 规则覆盖）`0` 语义由「跳过所有非空函数」改为「无上限」；需要跳过全部函数时请改用 `target_func` 排除规则。`[mixed_boolean_arithmetic]` / `[affine_encoding]` 的 `skip_total_insts = 0` 仍表示跳过所有非空函数。
- **BREAKING**：移除 `[mixed_boolean_arithmetic]` 与 `[affine_encoding]` 的 `min_bitwidth`（含 `target_func` 规则覆盖）。两个 Pass 不再提供位宽门控，直接覆盖各自支持的全部位宽：MBA 覆盖所有整数标量与整数向量元素位宽；仿射编码覆盖 `2..=128` 位标量整数与定长整数向量（可缩放向量与 `i1` 不编码）。请从配置中删除 `min_bitwidth`，否则 `deny_unknown_fields` 会导致整份配置解析失败并回退内置默认配置。
- CI 的 Windows runner 升级至 `windows-2025`；原生 Windows 宿主无法加载插件（不链接 LLVM 时符号无法解析；静态链接 LLVM 时与宿主 LLVM 构成双实例并堆损坏），原生 Windows 任务保持 `cargo test --lib`（`llvm21-link` 仅满足 Windows 链接，不代表支持加载）。新增 WSL2 任务：在 WSL2 中加载 Linux 插件并交叉编译 `x86_64-pc-windows-gnu` 产物，再经 interop 在真实 Windows 上运行 e2e / stress 共 20 个 target。
- 文档明确项目不追求也不保证可复现构建：各 Pass 允许使用运行期随机源进行多态随机化，相同源码、配置与工具链的多次构建可能生成不同 IR 与二进制产物，且当前不提供 `seed` 配置；同时保留「集合遍历顺序不得依赖 `HashMap`/`HashSet` 随机迭代顺序」的实现约定。
- **BREAKING**：所有配置结构统一启用 `deny_unknown_fields`，未知字段现在会导致整份配置解析失败并回退内置默认配置（此前部分配置段静默忽略未知字段）；请清理拼写错误或失效字段。
- 测试 harness：嵌套 Cargo 构建统一启用 `--locked`；rustflags 改用 `CARGO_ENCODED_RUSTFLAGS` 传递并保留宿主 flags；`opt` / 插件构建 / 端到端构建 / `cargo clean` 增加超时与输出尾部诊断；target 缓存加入覆盖构建参数与配置文件内容哈希的 `.config_stamp` 失效机制；`remove_leak` 与 `rust_remove_panic` 的 Cargo e2e / stress / 交叉测试改用自包含内联 TOML 配置。
- `ControlFlowEntanglement` 引入单函数新增块预算 `max_added_blocks`（默认 `384`，`0` 表示不处理站点，规则可覆盖）；相对上一发布版本的无上限行为，默认限制单函数新增块数，逐站点按最坏情况预留，预算不足时跳过该站点并记录日志；同时限制单次真实块候选模拟次数（8）、新增单函数累计模拟预算（4096），并对超过 512 块的函数禁用真实块/假回边模拟。
- `ControlFlowFlattening` 将 case 值查找改为只读哈希索引，降低入口/分发/终结符改写路径上的线性查找开销（行为不变）。
- 语义压测样例 `stress_cargo` 新增内嵌字节码 VM / 解释器负载，覆盖 CRC32 差分、宿主 FFI 回调、VM 符号导出嵌套调用、寄存器视图与错误语义检查。
- rs2ir：临时 Cargo 工程清单加入空 `[workspace]` 表；锁定缓存按 `extra_deps` 哈希隔离；恢复锁缓存后以 `--locked` 构建，失败时清理失效缓存并去 `--locked` 重试重建；`OLLVM_TEST_TARGET` 非法值告警并忽略；cargo/rustc 命令增加 600 秒超时；`mem_builtins` 编译失败不再永久缓存；构建根目录、`target_cache` 与单元目录增加 canonicalize / 独占创建 / 符号链接防护。
- 根 `build.rs` 按启用 LLVM 特性选择对应 `LLVM_SYS_*_PREFIX` 并输出 `rerun-if-env-changed`；符号资产构建期校验与 `cargo xtask symbols check` 对齐，并补充 deny 清单检查。
- `xtask symbols fetch` 统计并报告跳过文件 / 解析失败，解析失败或跳过超阈值时拒绝产出白名单；`write_symbols` 改为原子替换（写盘失败不再丢失旧资产）。
- **BREAKING**：移除 `xtask symbols import-legacy` 子命令，仅保留 `symbols fetch` 与 `symbols check`。
- `[rust_toolchain]` 校验按安全边界放宽并统一为 Path 语义：`toolchain` 接受安全字符集 `[A-Za-z0-9._-]`（1~64 字节，允许首尾空白与单个前导 `+` 并在校验前剥离，剥离后首字符不得为 `-` / `.`，末字符不得为 `.`，并拒绝 `.` / `..`），允许 `my-toolchain` 等自定义名；空或纯空白值告警回退 `stable`；`target` 允许架构段内出现 `.`（`thumbv8m.main` / `thumbv8m.base`），仍拒绝整体 `.` / `..` 段与路径分隔符；`target_dir` 改为按 `Path` 语义校验（当前宿主平台的绝对路径、无 NUL / 空段 / `.` / `..` 段），空格、非 ASCII 与 `+` / `@` 等普通字符允许。
- `target_func` 规则引擎：`scope` 新增 `unspecified`（别名 `unknown` / `plain`）；路径段解析不再受 64 段上限截断；首个命中的全 Pass 通配规则遮蔽后续专用规则时输出告警，提示专用配置不会生效。
- 配置解析失败改为 error 级日志，并输出配置文件路径、首个错误行的行号 / 列号与内容摘要（超长行截断），便于直接定位拼写或类型错误。
- `SymbolTarget::from_triple` 现在把 `*-uefi` 与 `*-cygwin` 也识别为 COFF（PE 目标文件格式），并修正原先的 `cygnus` 笔误；WebAssembly 目标不再借用 ELF / Mach-O / COFF 白名单并集（wasm 没有系统动态库解析）。
- `BasicBlockSplit` 放宽可切分范围：入口块将其 `alloca`（含动态大小）/ `llvm.localescape` / `llvm.stackprotector` / `llvm.coro.*` 等指令钉在块首之后才切分，切点严格位于最后一条钉住指令之后；`invoke` / `callbr` / `indirectbr` / `resume` 终结符与 `musttail` 留在尾段，landingpad / catchpad / cleanuppad 保持块首并允许切分其后缀；`catchswitch` 块仍不切分，最小可切块指令阈值降为 4。
- 测试 harness：`-Z build-std` 仅在目标标准库未安装时启用（按 `(toolchain, target)` 探测 `<target-libdir>` 并进程内缓存），可用 `OLLVM_TEST_FORCE_BUILD_STD=1` 强制；`default_target()` 改用 `rustc -vV` 的 `host:` 三元组（rustc 不可用时回退编译期推导）；原生 Windows 上 `run_opt` / `get_plugin_dylib` 快速失败并给出运行 `--lib`、WSL2 或交叉测试的指引。
- 工具链规则表的版本区间改为半开区间 `[start, next_start)`，上界由下一个 LLVM 版本的起点推导；CI 的 MSRV 任务改用 LLVM 21 验证（Rust 1.92 自带 LLVM 21），Linux LLVM 21 测试任务强制启用 `-Z build-std` 以保留全量覆盖。
- WSL2 测试计划新增 `wsl2_scoped` 标志：定向模式下没有 WSL2 目标时直接跳过任务，不再把空参数解释为「运行全部 WSL2 测试」。
- Mach-O 符号资产不再允许为空：`build.rs` 与 `cargo xtask symbols check` 统一要求至少 5000 条（与 ELF 一致）；同步修正 `deny-exact.txt` / `deny-prefixes.txt` 的分类注释（区分链接单元 / CRT 符号、TLS 符号、伪符号与版本节点）。

### Fixed

- 修复 macOS CI 全局 `OLLVM_TEST_TARGET` 覆盖 IR 用例内联 TOML 中显式 `[rust_toolchain].target`、在严格目标 triple 校验下导致 `AntiDisassembly` AArch64 等用例跳过注入失败的问题；`run_opt` 现对显式声明目标的用例移除继承的 `OLLVM_TEST_TARGET`，并将 `opt` 超时放宽到 300 秒以覆盖跨目标 `-Z build-std` 首次编译。
- 修复 `RemoveLeak` 将非 i8 的 `ConstantDataArray`（如 `[4 x i32]`）或 `zeroinitializer` / `undef` / `poison` 初始化器误当字符串取字节，导致 LLVM 断言、进程崩溃或写出与全局类型不匹配初始化器的问题；现递归擦除嵌套聚合常量与指令内联操作数，宽整数（16/32/64 位）序列仅在整段可映射为 ASCII 且含 `0` 码元时按低字节擦除（无 NUL 的小整数序列保持原样），命中具名结构体时按原类型重建（`LLVMConstNamedStruct`），写入前核对类型不一致则跳过并告警，其余全局与可扩展向量保持原样。
- 修复 `RemoveLeak` 的 `min_len` / `max_len` 错误约束整串长度导致短模式（如 `.llvm.`、`punycode{}`、`Tokio `）漏擦、超过 1024 字节的长串内路径被整体跳过的问题；现改为按正则匹配跨度判定，并同步校准内置规则长度下界。
- 修复 `RemoveLeak` 同名自定义规则校验失败（空 regex、编译失败或长度非法）时内置规则已被提前删除且不再恢复的问题；现先校验自定义规则，仅以有效规则在原位置覆盖内置规则。
- 修复 `RemoveLeak` 改写全局初始化器后仍保留 `GlobalsAA` 与函数分析缓存的问题；发生清理时现返回 `PreservedAnalyses::None()`。
- 修复 `RustRemovePanic` 在非 C 调用约定（如 `fastcc`）的 panic 调用点沿用原调用约定调用 `exit` / `llvm.trap` 的问题；现统一使用被调函数调用约定。
- 修复 `SliceObfuscation` 无法识别 `[N x i128]` 常量数组（LLVM 中表示为 `ConstantArray` 而非 `ConstantDataArray`）的问题，`width = 128` 规则现可正常命中并混淆。
- 修复 `SliceObfuscation` 无法混淆经 `ConstantExpr`（如非零偏移 GEP）间接引用的常量数组、且链接失败路径返回 `PreservedAnalyses::All` 的问题；现以运行期解密调用为叶子物化 ConstantExpr 为普通指令，并保守作废分析。
- 修复 `SliceObfuscation` Lazy 堆缓冲区仅自然对齐、但经 GEP 派生链的超对齐 Load/Store 与调用参数 `align` 属性未降级的问题（可能触发对齐假设 UB / SIGSEGV）。现以带节点预算的工作表先扫描指针派生链（覆盖 GEP、PHI、select、`ptrtoint` 后再 `inttoptr` 的 load、`<N x ptr>` 向量 GEP 后再 `extractelement` 的 load），再在替换引用前降级：load/store/atomicrmw/cmpxchg 的 align 不低于访问类型大小，`llvm.memcpy/memmove/memset.element.unordered.atomic` 的 align 属性必须保留且不小于元素大小；跟不住的操作码、超预算、对齐不足，或 `byval` / `inalloca` / `sret` / `preallocated` 实参，使整段常量保持原样（栈模式也拒绝这些 ABI 敏感实参，避免栈清零毁掉 `sret` 结果）。
- 修复 rs2ir 生成模块与宿主模块 target triple / DataLayout 不一致时仍强行覆盖并链接、可能产出错误布局 IR 的问题；现于链接前校验并拒绝不匹配模块（同样覆盖 `AntiDisassembly` 等 rs2ir Pass）。
- 修复 `ControlFlowFlattening` 未跳过含不可达基本块或 `llvm.experimental.deoptimize` 调用的函数、导致合法输入被改写为 verifier 非法 IR 或破坏 deopt 约束的问题：入口回边检查前移至规划阶段，先删除可安全移除的不可达块（含 EH 指令或 `blockaddress` 引用时跳过）；`deoptimize` 仅在返回值只用于紧邻 `ret` 时精确豁免；复用已有 `_llvm_cff_*` helper 时校验签名，不匹配或定义不全时改为链接新的 internal helper 而不是放弃平坦化。EH 岛（landingpad / WinEH funclet / invoke 桥接）按原 CFG 保持岛内终结符；动态 alloca 留在入口；`musttail` 调用允许平坦化但保持与 `ret` 相邻；新增 `max_total_switch_cases`。超过 512 块且含 EH pad 的函数在任何改写前跳过；删除不可达块后发生跳过时仍返回 `PreservedAnalyses::None`。
- 修复 `ControlFlowEntanglement` 对向量整数除/取模克隆出零除数、以及浮点转整数使用越界 `1.0` 导致 twin 运行期路径产生 UB/poison 的问题；现定长向量按元素角色逐 lane 合成 splat 常量，并区分非零浮点分母与范围内转换输入。
- 修复 `ControlFlowEntanglement` 对模块级幽灵状态使用非原子 volatile 访问（并发调用同一函数构成数据竞争 UB）且未移除被改写函数 `readnone` / `readonly` / `memory(...)` 等矛盾属性的问题；现改用 atomic monotonic + volatile 访问并剥离不兼容的内存/副作用属性。
- 修复 `ControlFlowEntanglement` 克隆带 `inalloca` / `swifterror` 等 ABI 敏感参数属性或非 C 调用约定的调用并替换实参为 scratch 缓冲区、产出 verifier 非法 IR 的问题；现仅克隆 C 约定、无 ABI 敏感属性且对齐要求不超过 scratch 缓冲区的调用。
- `ControlFlowEntanglement` 按块处理 WinEH funclet：pad 入口块保持原样，普通 funclet 块可纠缠，守卫调用携带 `"funclet"` operand bundle，假边不跨 funclet。
- 修复 `MixedBooleanArithmetic` 仅对字面 `undef`/`poison` 插入 `freeze`、派生 undef（如 PHI/select 结果）在 MBA 展开中被重复求值导致误编译的问题；现对所有非常量操作数无条件 `freeze`，并在失败路径仍返回 `PreservedAnalyses::None`。
- 修复 `AffineEncoding` 在重编码结果位型恰为已有编码 SSA 值时覆盖其密钥映射导致后续使用者按错误密钥解码的问题；冲突时现复制独立 SSA 值并绑定新密钥，同时清理被替换指令的过期缓存。
- 修复 `AffineEncoding` 将 i64 大移位量常量截断为 `u32` 后误判为合法移位并改写的问题，以及未跳过不可达块、失败路径已插入指令仍按未修改返回 `PreservedAnalyses::All` 的问题。
- 修复 `AntiDisassembly` 对非 UTF-8 函数名使用 lossy 字符串回查导致 panic/进程 abort 的问题（现保留原始函数句柄），并修正 `landingpad` 门控只检查首条指令遗漏前导 PHI、token 仅检查结果类型遗漏操作数的问题；模块目标架构与 rs2ir 编译目标不一致或模板不含内联汇编时现报错并跳过注入。
- 修复配置数值字段越界或为负数时反序列化直接失败导致整份配置回退默认、重新启用显式禁用 Pass 的问题；`u8` / `usize` 及对应规则覆盖字段现接受有符号整数：`u8` 饱和到 `0..=255`，`usize` 负值告警后按 `0` 处理（`skip_total_blocks` 的 `0` 表示无上限，`skip_total_insts` 的 `0` 表示跳过所有非空函数），`Option<usize>` 负值告警后回退为未设置并继承全局默认，随后由 `finalize()` 归一。
- 修复 `target_func` 规则的 `func` 与 `path` 段未裁剪首尾空白、空白项被静默保留导致匹配失败的问题；空白项现在会告警并丢弃。
- 修复 Mach-O 目标错误剥离符号前导 `_`（如将 `_exit` 错解析为 `exit`、`__cxa_atexit` 错解析为 `_cxa_atexit`）的问题；`__imp_` / `_imp_` 前缀仅对 COFF 生效，ELF 非默认版本 `foo@VER` 不再盲目截断为 `foo`。
- 修复非 Windows 宿主错误接受 Windows 盘符 / UNC 路径作为 `rust_toolchain.target_dir` 的问题；默认临时目录回退值同样通过 `is_valid_target_dir` 校验。
- 修复全局符号解析缓存通过 `Box::leak` 永久泄漏的问题，改为容量上限 65536 的有界 `Arc` 缓存。
- 修复系统库白名单 LZ4 解压失败时 panic 的问题，现输出一次性告警并降级为空白名单。
- 脱敏配置告警日志：配置文件路径仅显示文件名，`remove_leak` / `slice_obfuscation` 不再回显正则、substrings、Base64 与 subarr 原值，`rust_toolchain.target_dir` / `toolchain` / `target` 不再回显原值。
- 修复 `ResolveDeclare` 对非 `load ptr` 的 `__imp_*` 使用仍插入块顶解析调用后保留声明的死调用问题，并修正 `PreservedAnalyses`：数学内建提升、mem 桩注入及链接失败等已修改/可能修改模块的路径不再返回 `PreservedAnalyses::All`。
- 修复 `ControlFlowEntanglement` 在只有语义双胞胎站点且 twin 纯计算池含 `ptrtoint` / `bitcast` 等指针操作数时未创建 scratch 全局量并静默跳过克隆的问题；普通调用克隆不再因被调函数指针操作数误创建 scratch 全局量。
- 修复 `SliceObfuscation` 栈解密调用安全判定：拒绝 `musttail` 调用本身与 `byval` / `inalloca` / `sret` / `preallocated` 实参；operand bundle 按输入逐个检查是否等于或派生自缓冲区指针，仅拒绝真正捕获的调用；内存 intrinsic 只读豁免仅用于声明式 `llvm.memcpy.*` / `llvm.memmove.*` / `llvm.memcmp.*`；函数内无关 `musttail` 不阻止其它候选使用栈模式，紧邻 `musttail` 的 `ret` 跳过收尾清零，并在父函数其它 `ret` 前插入 volatile `llvm.memset` 擦除栈解密缓冲区（同时修复此前 `llvm.memset` volatile 标志实际未生效的问题）。
- 修复 `AffineEncoding` 在边界块检测中对非 CallBase 指令调用 `LLVMGetNumOperandBundles` 的不安全前提，并确保 `musttail` 与 `ret` 之间（含可选 `bitcast`）不插入编码指令。
- 修复 `ControlFlowFlattening` 的 EH 岛分发 switch 直接指向岛块而非 trampoline 的问题；`helper_abi_compatible` 追加 `signext` / `zeroext` ABI 属性校验，栈槽类型判定拒绝 `void`；跳过函数统计与 `max_native_switch_cases = 0` 日志口径同步修正。
- 修复 `RustRemovePanic` 对 `slice*_fail` 入口的前置过滤遗漏 `_fail` 叶子、导致 `core::slice::slice_error_fail` 等入口未被处理的问题；间接引用重定向仅在存在可改写引用时创建终止桩，避免无改写时仍修改模块却返回 `PreservedAnalyses::All`。
- 修复 `AntiDisassembly` 中间块遗漏 `indirectbr` / `callbr` 终结符支持的问题，注入统计改为按实际成功注入的函数与站点计数；`MixedBooleanArithmetic` 日志统计标签补充 `select`；`ResolveDeclare` 未知目标日志改为 ELF / Mach-O / COFF 并集说明；`SliceObfuscation` 安全跳过汇总日志覆盖无法跟踪派生链的情况，外部可见全局常量日志明确保留定义与明文初始化器。
- `[rust_toolchain] toolchain` 允许首尾空白与单个前导 `+` 并在校验前剥离，`++` 等非法值回退 `stable`，空或纯空白值告警回退；`remove_leak` / `slice_obfuscation` 的 `min_len = 0` 归一补告警。
- `rs2ir` 的 `mem_builtins` 编译路径显式设置 `RUSTC_BOOTSTRAP=1`，使匹配 LLVM 主版本的 stable 工具链配合 `rust-src` 也可生成 mem IR。
- 修复 `MixedBooleanArithmetic` 与 `AffineEncoding` 替换后丢失原指令 debug location 的问题（新建中间/结果指令继承 `!dbg`）。
- 修复 `logger` 在宿主已安装 logger 时仍覆盖宿主全局日志级别的问题。
- 修复 `ir_utils::for_each_user` 预取 `Use*` 在回调删除当前 User 时可能访问悬垂指针的问题；现先快照 User 再回调。
- 修复 ThinLTO GUID 与 LLVM `GlobalValue::getGUID()` 不一致及链接后按名称补 GUID 可能漏补/命中错误对象的问题：外部链接取名称 MD5 前 8 字节小端 u64，`Internal` / `Private` 链接按 `getGlobalIdentifier` 拼接源文件名前缀并去除名称前导 `\x01`，于链接前直接为源模块定义写入 `!guid`。
- 修复根 `ollvm.toml` 中 `[basic_block_split]` 的 `max_added_blocks` / `split_pct` / `skip_total_blocks` 示例值与源码及文档默认值不同步的问题（同步为 `96` / `75` / `4096`）。
- 修复 `RustRemovePanic` 同一基本块多个直接 panic 调用按 Use 链表顺序改写时，`change_to_unreachable` 删除后续指令导致快照项悬空并触发 `Call instruction must have a parent BasicBlock` 中止的问题；现按基本块指令顺序从后往前改写并跳过已脱离基本块的指令。`is_panic_leaf` 不再使用 `starts_with("panic")`，`std::thread::panicking` 等 `panicking` 叶子不再被误认作 panic 入口；预过滤增加 `alloc_error`，无 `::` 的 `no_mangle` 符号（如 `__rust_alloc_error_handler`）按叶子表直接识别。终止符号类型不兼容时改为生成带 `call void @llvm.trap()` + `unreachable` 函数体的 `define internal` 专有符号，不再留下没有函数体的外部 `declare`。
- 修复 `ConstantExpr` 节点预算耗尽被当成「不引用目标」，导致 `add` / `sub` 一侧已物化为运行期值而另一侧仍残留引用原声明的 `ConstantExpr` 的静默半替换问题；预算耗尽现整次物化失败并删除已插入指令，支持 `add` / `sub` / `trunc` 等物化，调用方仅在完整成功时替换用户。
- 修复 `ControlFlowFlattening` 在超过 512 块的含 EH pad 函数上把空集当作「没有 cleanup」而放行未闭环检查的问题；现超过 cleanup 分析上限且含 EH pad 时在平坦化前跳过，且 `pad_dominated_blocks` 以显式失败信号区分「算不了」。删除不可达块后因形状门控跳过的路径现正确传出 `modified`，不再在 IR 已修改时返回 `PreservedAnalyses::All`；规则级 `skip_total_blocks` 负值改为回退为未设置并继承全局上限（全局负值仍按 `0` 即无上限告警）。
- 修复配置负值告警对所有阈值都写死「0 表示无上限」的误导（`skip_total_insts = 0` 是跳过全部非空函数，`max_added_blocks = 0` 是不处理站点）；`[rust_toolchain].toolchain` 直接拒绝 `.` / `..` 与首尾为 `.` 的名字；`deny-exact.txt` / `deny-prefixes.txt` 在运行期对原名、查询名、回退名与候选名硬拒绝，优先于白名单命中、`whitelist = "off"` 与 `extra` 显式规则。仿射编码的 `trunc` 仅在编码成功并确定改写后清除 `nsw` / `nuw` 标志，失败路径保持原标志且不误报已修改。
- 修复 `AffineEncoding` 读取 `i128` 常量经 `LLVMConstIntGetZExtValue` 截断低 64 位的问题（`> 64` 位走有符号十进制重解析并掩码）；其自身 PHI 统一密钥与 `poison_refinement_enabled` 的非法 poison 标志交互见上文。
- 修复 WSL2 定向跳过只认 `WSL2_TEST_SCOPED=1`、而 workflow 传入布尔值且未转发给 WSL 导致空参数跑完全部测试的问题；脚本现同时接受 `--scoped` 参数与 `1` / `true` 环境变量，workflow 显式传参。

### Security

- `RemoveLeak` 的 DEBUG 日志不再回显被擦除的敏感原文，仅记录规则名、匹配偏移与长度。
- `RemoveLeak` 擦除时保留匹配区间内的 NUL（`0x00`）终止符，避免自定义正则（如 `src/.*`）破坏 C 字符串语义。

## [0.1.1-rc4] - 2026-12-21

### Added

- 新增 `ControlFlowEntanglement`（`cfe`）Pass：为无条件 `br`、条件分支 `br i1`、`switch` 目标与 `invoke` 正常后继生成不透明谓词守卫；假边按 `real_block_pct` 指向同函数原始真实基本块或克隆垃圾块（rich 假块拓扑含多出口、假回边/局部假环与随机打散布局，支持含 PHI 目标并同步所有 PHI incoming），条件分支 / `switch` / `invoke` 通过 trampoline 块承接原目标；支持运行期语义双胞胎分支（`twin_pct`），谓词桩、守卫混合模板与函数级 state / scratch 全局量采用随机命名与随机化构建以消除统一指纹。
  - 配置段 `[control_flow_entanglement]`：`enabled`、`other_pct`、`skip_total_blocks`、`uncond_pct`、`cond_br_pct`、`switch_pct`、`invoke_pct`、`twin_pct`、`pred_level`、`real_block_pct`；接入 `target_func` 规则键 `control_flow_entanglement` 与规则级覆盖；
  - 与 `bbs` 组合为 `-C passes=bbs,cfe`（先切分、再纠缠）；兼容 LLVM 21 ~ 23，重复运行时排除自生成的 `__llvm_cfe_blk*` 块，垃圾块克隆池清除指令标志与 metadata 并合成安全操作数；EH pad / funclet / 含 token 块、`invoke` unwind 边等保持跳过，真实块假边经 SSA/EH 支配校验。
- 新增 `MixedBooleanArithmetic`（`mba`）Pass：将整数标量及整数向量（固定宽度 `<N x iM>` 与可扩展 `<vscale x N x iM>`）的 `add/sub/xor/and/or` 与 `icmp eq/ne` 替换为等价混合布尔算术表达式；向量按 lane 并行展开，不引入常量分裂或噪音池。
  - 配置段 `[mixed_boolean_arithmetic]`：`enabled`、`other_pct`、`skip_total_insts`、`max_replaced_insts`、`inst_pct`、`min_bitwidth`、`simd_enabled`、`poison_refinement_enabled`；接入 `target_func` 规则键 `mixed_boolean_arithmetic` 与规则级覆盖；
  - 支持标量/向量元素位宽门控、`naked` 函数跳过、`undef`/`poison` 操作数 `freeze`；默认允许带 `nsw`/`nuw`/`disjoint` 标志指令的合法 poison refinement，`icmp samesign` 始终跳过。
- 新增 `AffineEncoding`（`ae`）Pass：模 `2^n` 仿射编码运算替换，将整数标量运算改写为编码域 `E_K(x) = a*x + b (mod 2^n)` 运算，支持逐 SSA 值独立随机密钥与重编码融合、常量折叠、不封闭操作的边界解码、`icmp eq/ne` 编码域比较、PHI 入边解码与 `trunc` 低位兼容密钥。
  - 配置段 `[affine_encoding]`：`enabled`、`other_pct`、`skip_total_insts`、`max_replaced_insts`、`min_bitwidth`、`encode_pct`、`rekey_pct`；接入 `target_func` 规则键 `affine_encoding` 与规则级覆盖；
  - `icmp eq/ne` 改写不消耗 `max_replaced_insts` 预算；带 `nsw`/`nuw` 的 `trunc` 与 `icmp samesign` 等形态按标志约束保持原指令或边界解码，避免引入错误 poison。
- 新增 `ControlFlowFlattening`（`cff`）Pass：将函数控制流改写为 PRNG 状态机分发器，通过 `rs2ir` 编译 `SplitMix64` / `Xoshiro256PlusPlus` / `Cwg64` 的 `init` / `peek` / `consume` helper，在栈上维护不透明 PRNG 状态；PHI 与跨块 SSA 值降级到栈槽，原基本块随机排序后生成 switch 状态机分发器并支持诱饵 case。
  - 配置段 `[control_flow_flattening]`：`enabled`、`other_pct`、`skip_total_blocks`、`max_native_switch_cases`、`max_fix_stack_iters`（有效下限 `2`，`0` / `1` 归一为 `2`）、`decoy_cases_pct`、`dispatch`（`splitmix64` / `xoshiro` / `cwg`，默认 `xoshiro`）；接入 `target_func` 规则键 `control_flow_flattening` 与规则级覆盖；
  - 跳过含非静态 / 非 entry alloca、token / EH / `musttail`、含 target extension / `x86_amx` 等不支持栈槽降级结果类型（含聚合嵌套）、`returns_twice`（穿透 `GlobalAlias` 链识别）与协程敏感 intrinsic、原生 switch 超限或缺少可安全改写终结符的函数，避免产生非法 IR；helper 按生成器族按需编译并复用，存在不完整定义时跳过平坦化以避免符号冲突。
- 新增 `AntiDisassembly`（`ad`）Pass：通过 `rs2ir` 编译 `anti_disassembly!` 模板函数，并借助 `AlwaysInlinerPass` 与 `GlobalDCEPass` 在选中函数入口及可选中间基本块注入反反汇编内联汇编；支持 x86 / x86_64 / AArch64（含 `arm64` LLVM 三元组别名）。
  - 配置段 `[anti_disassembly]`：`enabled`、`other_pct`、`insert_count_max`、`insert_pct`、`asm_count`、`asm_garbage`；接入 `target_func` 规则键 `anti_disassembly` 与规则级覆盖；
  - 命中函数入口必定注入（入口不安全时整函数跳过并告警），允许以 `invoke` 终结的块与含 `musttail` 的入口块注入，`musttail` 中间块跳过；模板与调用点均显式标记 `nounwind`，模板依赖 `anti-disassembly` 0.1.2（固定启用 `red-zone-safety` 特性），链接后内部化并处理 MergeFunctions 产生的 `GlobalAlias` 以兼容 macOS。
- 新增 [赞助说明](docs/sponsorship.md) 与 GitHub Sponsor 入口，支持 USDT（TRON TRC-20 / BNB Smart Chain BEP-20）。

### Changed

- 调整内置默认配置以提升开箱即用强度（仅改变未显式配置时的默认值）：`slice_obfuscation` `other_pct` 0 → 20；`resolve_declare` `other_level` 0 → 1；`basic_block_split` `max_added_blocks` 30 → 96。
- **BREAKING**：`TargetFuncRule.passes` 由字符串/数组改为 `HashMap<String, PassRule>`，规则中的 Pass 名统一为 snake_case（`resolve_declare`、`basic_block_split` 等，日志展示用 `PASS_NAME` 保持 PascalCase），语法为 `passes = { resolve_declare = { level = 3 } }`；顶层 `level` 字段移除，`resolve_declare` 规则等级迁至 `passes.resolve_declare.level`。旧 `pass = [...]` / `passes = [...]`、PascalCase 键与顶层 `level` 不再接受，请同步更新配置文件。
- **BREAKING**：统一 `target_func` 未命中时的配置命名：`resolve_declare` 的 `level` 重命名为 `other_level`，`basic_block_split` 的 `prob_pct` 重命名为 `other_pct`；旧配置键不再识别，请同步更新配置文件。
- **BREAKING**：将 `BasicBlockSplit` 拆分为纯切分 Pass 与独立的 `ControlFlowEntanglement` 边纠缠 Pass，并简化 `[basic_block_split]` 配置：
  - `BasicBlockSplit`（`bbs`）仅保留长基本块随机切分并留下无条件 `br`，移除谓词桩链接、垃圾块、真实块假边与 `rs2ir` / `rust-src` 依赖；`max_added_blocks` 仅统计新增切分子块预算；
  - 保留 `enabled`、`other_pct`、`max_added_blocks`、`split_pct`、`skip_total_blocks`；移除 `mandatory_blocks`、`max_splits_per_block`、`bogus_min`、`bogus_max`、`pred_level`，将 `min_segment_insts = 2`、`min_block_insts = 5` 降为内部常量，并将 `max_total_blocks` 重命名为 `skip_total_blocks`（默认 `4096`）；全局段与规则覆盖表启用 `deny_unknown_fields`，未知字段会在配置解析时报错；
  - 新增 `split_pct`（默认 `75`，`0..=100`）：单函数目标新增块预算利用率，`target = ceil(max_added_blocks * split_pct / 100)`，`0` 等效不切分；候选块继续按指令数降序处理，单块刀数改由内部凹曲线 `ceil(sqrt(ceil(len / 2))) - 1` 决定并受剩余预算与块容量约束；
  - `target_func` 规则 `passes.basic_block_split` 可覆盖 `max_added_blocks`、`split_pct` 与 `skip_total_blocks`；
  - 推荐流水线顺序为 `-C passes=bbs,cfe`（先切分再纠缠）；只显式列出 `basic_block_split` 的 `target_func` 规则不会让 `cfe` 生效，需要同时列出 `control_flow_entanglement` 或使用通配规则；单独运行 `bbs` 仅产生无守卫的无条件 `br` 链，混淆效果依赖 `cfe`。
- 统一 Pass 命名约定：`ModulePass::name()` 与日志标签使用 PascalCase（`RemoveLeak`、`RustRemovePanic`、`SliceObfuscation`、`ResolveDeclare`、`BasicBlockSplit` 等），配置段、`target_func` 规则键与 `-C passes` 长名统一使用 snake_case（`resolve_declare`、`basic_block_split` 等）。
- 升级依赖并刷新 `Cargo.lock`：`lz4_flex` 0.13 → 0.14、`object` 0.39 → 0.41、`llvm-pass` 0.4.2、`rustc-hash` 2.1.5、`memchr` 2.8.4、`toml` 1.2.3、`serde` 1.0.230；`llvm-pass 0.4.2` 提供原生 `AlwaysInlinerPass`、`VerifierPass` 与 `FunctionRef` 属性/链接性辅助接口。
- 升级 `lib-unknown` 依赖链至 `0.8.1`：主项目 `lib-unknown` 由 `0.7.0` 更新，`rs2ir` 临时工程同步升级 `lib-unknown-sys` 0.8.1 与 `obfstr2` 0.8.1；解析桩改用 `lib_unknown_sys::resolve::resolve`。
- 测试 harness 的编译产物符号解析统一改用 `object` crate：替换手写 ELF64 `.dynsym` 与 PE32/PE32+ 导入目录解析，并移除 Mach-O 的 `nm` 外部兜底；现原生支持 ELF 32/64 位、PE 与 Mach-O（含 fat/universal），仅作为 `dev-dependencies` 引入，不影响插件运行期依赖。

### Fixed

- 修复 `[rust_toolchain] target_dir` 校验接受绝对路径中 `.` / `..` 段的问题，拒绝路径穿越并补充对应单测。
- 修复 `RustRemovePanic` 在目标仅被间接引用、无实际改写时仍创建/修改 `exit` / `llvm.trap` 声明却返回 `PreservedAnalyses::All` 的问题；无改写时保持 IR 不变。
- `BasicBlockSplit` 在无可切分函数时不修改 IR 并返回 `PreservedAnalyses::All`；整函数跳过新增 `naked` 与 `returns_twice` 属性保护。
- 删除未文档化的临时环境变量开关 `OLLVM_TEMP_NO_HIDDEN`。
- 更正文档与 CHANGELOG 中的若干事实偏差：`ControlFlowFlattening` 的 `max_native_switch_cases` 按单个原生 switch 的 case 数判定、`v0.1.1-rc3` 发布说明中的 `-nostartfiles` 链接参数（实际使用 `-lc`，原文误写为 `-lm`）、`CACHEDIR.TAG` 由 Cargo 生成而非测试 harness 写入。
- 统一 `ResolveDeclare` 动态解析失败语义：删除 Pass 内的 `trap_fn_ref` 与跳板判空，
  失败行为收敛到解析桩并按声明链接属性自动选择——强未定义 / `dllimport` 导入在解析
  失败时通过 `lib_unknown_sys::io::eprint` 输出诊断并执行目标平台 trap，`extern_weak`
  弱导入返回空指针并缓存失败结果；同一符号名下的强弱声明按「符号名 + 失败策略」拆分
  解析桩，跳板、指令级替换与 `__imp_*` 槽共享统一语义。`rs2ir` 临时工程启用
  `lib-unknown-sys` 的 `io` 特性（零分配、Windows 零导入解析）。

## [0.1.1-rc3] - 2026-12-15

### Added

- 新增 `BasicBlockSplit`（`bbs`）Pass：移植旧 C++ 项目 `basic_block_split`
  思想，把长基本块随机切分并以不透明谓词守卫切分边，假分支插入填有克隆纯
  指令的垃圾块。不透明谓词不再手写 IR 恒等式，改由 `rs2ir` 在 Pass 期编译
  `lib-unknown-opaque` 生成的 10 个谓词桩（fast/medium/heavy 三层）并链接进
  宿主模块（进程内 `LazyLock` 缓存、无切分时不付编译成本）；选函数复用
  `target_func`（显式规则强制/排除，未命中走 `prob_pct` 抽样），强度与预算
  由 `[basic_block_split]` 配置段控制。
- 新增 Linux → Windows 交叉编译 Cargo e2e 测试：每个 Pass 提供
  `test_cargo_cross_linux_x86_64-pc-windows-gnu.rs`，以
  `x86_64-pc-windows-gnu` 构建 PE 产物并在 Wine 中运行验证；测试 harness
  对非 Windows 宿主上的 `.exe` 自动调用 Wine，并向 `rs2ir` 注入与构建一致
  的 `OLLVM_TEST_TARGET`；`rs2ir` 在目标标准库未安装时自动改用
  `-Z build-std` 编译运行期桩；CI Linux 任务安装 `wine` / `wine64` 与
  `gcc-mingw-w64-x86-64`。
- 新增 macOS → Windows 交叉编译 Cargo 测试：每个 Pass 提供
  `test_cargo_cross_macos_x86_64-pc-windows-gnu.rs`，以
  `x86_64-pc-windows-gnu` 构建 PE 后通过 Wine 运行，并叠加 PE 静态效果校验
  （明文擦除、PE 导入表差分、panic 文本移除、BBS `ghost_state` 链接）。
  Homebrew 的 `wine-stable` cask 因 Gatekeeper 校验失败已禁用，CI macOS 任务
  安装 Rosetta 2 与 Gcenx Wine 11.23（含 GStreamer）。
- `rs2ir` 内部编译入口抽出 `compile_ir_unit(fns, extra_deps)` 支持按单元追加
  临时工程依赖（锁缓存标签隔离），`to_ir` 签名与既有行为不变。

### Changed

- `BasicBlockSplit` 采用按块门控：含 token 型指令、musttail 调用或 EH/间接跳转
  终结符的块单独跳过，其余块在含 unwind 的函数中也能正常切分；整函数跳过
  `rust_eh_personality`（由展开器直接调用，不可注入谓词与垃圾块，macOS 上实测
  全量作用于 build-std 时会导致启动崩溃）。
- 升级 `llvm-pass` 0.3.2 → 0.4.0：上游已修复 MSVC `-isystem` 传递与
  `--cxxflags` 清洗、新增 `llvm*-link` 链接模式选择器与加载期版本自检、
  `PreserveCFG` 不再引用 `CFGAnalyses::SetKey`。据此移除 Windows CI 的
  编译器包装器、静态组件库 `RUSTFLAGS` 列表与 target-all 空桩（Windows
  改用 `llvm21-link`，仅保留 `/MT` 对齐与 libxml2s 兜底）。
- `resolve_declare` 白名单增加构建期 LZ4 压缩：`build.rs` 将
  `assets/symbols/*.symbols` 压缩到 `OUT_DIR`，运行时通过 `include_bytes!`
  嵌入并在首次查询时用 `LazyLock<Box<[u8]>>` 懒解压；查找改为解压字节上的
  零分配行二分。当前资产约 2.75 MB，LZ4 后约 1.10 MB（2.49x），减少约
  1.65 MB 只读数据。
- `resolve_declare` 的系统库白名单改为资产化维护：删除
  `tools/gen_resolve_whitelist.py` 与 70k 行生成源，数据迁移到
  `assets/symbols/{elf,macho,coff}.symbols`，由新的 Rust `xtask` 抓取、剔除、
  排序和校验；数据由 `build.rs` 压缩后嵌入，运行时使用字节行内二分查找。
  `cargo xtask symbols check` 纳入 CI，`.github/workflows/symbols.yml` 定时从
  `lib-unknown-sys` 的 `SYSTEM_DIRS`、musl、Android NDK、Windows
  System32/SysWOW64 与 macOS SDK `.tbd` 更新白名单并开 PR。生成器按 resolver
  的 `finalize` 条件过滤 TLS、地址 0、hidden 可见性与非法 binding，Mach-O 跳过
  `thread-local-symbols`；不再依赖 libc-database。生成时恢复
  `deny-exact.txt` / `deny-prefixes.txt` 剔除规则，并修正 Mach-O 前导 `_` 与
  COFF 32 位修饰名的匹配问题。
- 将 IR 链接、IR 改写、Rust→IR 编译与 Pass 专用桩源码模板收敛到
  `utils::ir_utils`：`link`、`rewrite`、`rs2ir`、`stubs` 与 `llvm_raw` 子模块保持
  私有，跨 Pass API 从模块根统一导出；同时删除未使用的 `utils/predicates.rs`。
- `resolve_declare` 解析桩统一采用 `lib-unknown-sys` 的 auto-open 语义：未命中已加载
  模块时仅扫描系统库目录并按需加载，移除 8 次忙重试、ELF/Mach-O 的冗余 ABI 候选
  （COFF x86 仍保留修饰名回退），普通构建不再需要仅为 `pow` 保留 `-lm`；`resolve`
  的内部缓存、ELF 版本回退与系统库优先级直接复用。`-nostartfiles` 极限用例仍需
  通过 `-lc` 确保存在动态解析环境。测试与配置
  文档同步更新。
- 测试工具链探测改为「规则表 + 运行时实测」：通过 `rustup toolchain list` 枚举本机
  工具链，按 LLVM 21 ~ 23 的 Nightly 日期 / Rust 版本区间、CI 固定版本与 `rust-src`
  状态排序，并用 `rustc -vV` 最终校验；`OLLVM_TEST_TOOLCHAIN` 仍是最高优先级，
  但会校验 LLVM 主版本，未安装与版本不匹配分别给出明确错误。新增
  `tests/toolchain_rules.rs` 覆盖解析与排序逻辑。
- **BREAKING**：`resolve_declare` 移除 9 个配置字段且不做兼容处理：
  `enable_builtins` / `resolve_functions` / `resolve_data` / `resolve_delay_load` /
  `try_abi_candidates` / `resolve_plain_c` / `resolve_mangled_imports` /
  `resolve_dso_local` / `resolve_hidden_visibility`。函数与全局数据声明一律处理；
  `dso_local`、`hidden`/`protected` 与延迟加载槽固定跳过；ABI 回退仅保留 32 位
  COFF 修饰名。抽样（`other_pct`）、`target_func` 规则、`stub_mem_builtins` 与
  `resolve_math_intrinsics` 保持不变。
- **BREAKING**：`resolve_declare` 新增「系统库白名单」作为符号选择的**入口闸门**
  （在 `target_func` 规则、`other_pct` 抽样与 `dso_local` / 可见性过滤之前），
  避免非白名单 mangled 声明触发全模块 SlotTracker。只有 resolver 系统目录中可解析的
  导出会被改写为动态解析；仅存在于静态归档、自定义库、TLS 或 Mangled 声明中的符号
  保持原导入（若 `ZSTD_*` / `BZ2_*` / `sqlite3_*` 等已作为系统共享库安装，则可被解析）。
  白名单按目标平台分区（ELF / Mach-O / COFF），数据位于
  `assets/symbols/*.symbols`，由 `cargo xtask symbols fetch` 生成，生成时按
  `deny-exact.txt` / `deny-prefixes.txt` 剔除链接单元 / CRT 提供的符号。
- **BREAKING**：LLVM 支持范围调整为 21 ~ 23，移除 `llvm18` / `llvm19` / `llvm20`
  Cargo 特性；默认特性仍为 `llvm23`。这与项目 MSRV Rust 1.92 对齐：LLVM 21 对应的
  Rust 1.92 工具链满足 `rs2ir` 依赖要求，LLVM 18 ~ 20 对应工具链低于 1.92。
- 测试目录按 Pass 重组为 `tests/passes/<pass>/`：每个 Pass 独立维护
  `demo_llvm_ir/`（IR 样本）与 `demo_cargo/`（仅保留该 Pass 效果验证所需的
  最小工程）；`resolve_declare` 额外提供 `demo_cargo_nostartfiles/` 与零导入测试。
  程序语义正确性改由独立于所有 Pass 的公共压测
  样例 `tests/samples/poj_cargo` 验证：每个 Pass 的 Cargo 测试都会用自己的配置
  编译并以 `gate` profile（fat LTO / 单 CGU / unwind）运行该样例的全部检查项。
  原先共用控制流自检 `tests/common/demo/flow.rs` 已删除。
- 测试目标按「一文件一用例」拆分：`tests/passes/<pass>/test_<layer>_<scenario>.rs`
  每个文件只包含一个 `#[test] fn run()`，Cargo 目标名统一为
  `<pass>_<layer>_<scenario>`；`resolve_declare` 零导入用例共享的构建配置抽取到
  `tests/passes/resolve_declare/support.rs`。
- `resolve_declare` 的压测改为在公共样例上做导入表差分：基线（关闭 Pass）128 个
  未定义动态符号，启用后降至 32 个；打开 `stub_mem_builtins` /
  `resolve_math_intrinsics` 后进一步消除 `mem*` / `strlen` / `pow`，剩余
  `malloc` / `free` / `__assert_fail` 等来自 `zstd-sys` 的 C 目标文件，不经 rustc，
  属于 Pass 触及不到的部分。

### Fixed

- 修正测试 harness 的符号解析与构建并发边界：
  - `nm` 兜底在调用成功但输出为空时不再误判为解析失败（Mach-O 零未定义符号不再
    panic），并归一化 Mach-O 符号的前导下划线；移除会把已定义符号当成未定义符号的
    `-gU` 兜底。
  - PE 导入表解析只在节原始数据范围内做 RVA → 文件偏移映射，避免
    `virtual_size > raw_size` 时读到下一节的字节；非序号导入按规范取低 31 位 RVA。
  - 同一 `target_dir` 的清理与构建增加进程内串行锁，避免 `remove_dir_all` 与并发
    构建互相破坏；测试进程轮询改为 1ms → 50ms 指数退避。
- 修复 `resolve_declare` 在 ThinLTO（`-C linker-plugin-lto`，例如 `-Z build-std`）下导致
  `rustc` 崩溃 / `LLVM ERROR` 的问题：
  - 不再对 `GlobalValue`（Constant）调用 `LLVMReplaceAllUsesWith`。当声明只剩
    LLVMContext 中的「死 ConstantExpr」引用时保留原声明（它已无活引用，不会产生动态导入），
    避免就地改写 uniqued ConstantExpr 破坏 LLVM 常量池，导致 `ModuleSummaryIndex`
    读到损坏指针而 SIGSEGV。
  - 为链接进宿主模块、却缺少 `!guid` 元数据的定义补齐稳定 GUID（同名符号在各 CGU 中
    一致）。LLVM 的 `GlobalValue::getGUID()` 对非声明值要求已分配 GUID，否则为未定义
    行为，会报 `expected function definition memcmp/memcpy ... associated value info`。
  - 修正此前「剥离外部 IR `!guid`」的错误做法：ThinLTO 模块依赖该元数据。
- `stub_mem_builtins` 在模块已定义 `mem*`/`str*` 符号时跳过注入，避免重复定义干扰
  LTO 摘要索引。
- 修复 `clippy -D warnings` 报告的 `as_chunks`、`Option::map`、自动解引用和可折叠 `if` 问题，
  并将 `rust-version` 明确为 `1.92`（与 `lib-unknown 0.7` 等依赖的 MSRV 一致）。
- `stub_mem_builtins` 生成的临时 crate 启用 `cold_path` 特性门并允许已稳定的特性门，
  修复 Rust < 1.95（如 LLVM 21 对应的 Rust 1.92）下 `resolve_declare` 端到端测试
  因 `core::hint::cold_path` 不稳定而失败的问题。
- `stub_mem_builtins` 临时 crate 启用 `unmangled-names` 并使用 v2 缓存键，避免新版
  `compiler-builtins` 的 C 符号导出模式与旧缓存不兼容；同时移除 `rs2ir` 生成
  依赖表内联表的尾逗号，兼容严格 TOML 解析。
- 使用 harness 检查 Cargo 生成的 `CACHEDIR.TAG`，并用插件 mtime 戳记
  判断复用，避免 Cargo 在依赖目录中展开缓存或在插件更新后复用陈旧构建。
- `ResolveDeclare` 的 `ConstantExpr` 兜底路径改为以运行期解析调用作为叶子重建表达式。
  旧实现用目标声明物化 `ptrtoint` / `getelementptr` / `bitcast`，会被 `ConstantFolder`
  重新折叠成常量表达式，导致 `ptrtoint (ptr @weak_sym to i64)` 之类的检查永远无法替换；
  LLVMContext 中残留的死 `ConstantExpr` 还会让声明无法删除。std 的
  `__cxa_thread_atexit_impl` 正是该路径，修复后可从 `.dynsym` 中移除。
- 删除声明前会递归忽略没有实际 User 的死 `ConstantExpr`，避免 `LLVMGetFirstUse`
  把常量唯一化表中的孤儿表达式误判为活引用。

### Added

- CI 检查/测试矩阵扩展到 Linux、Windows 与 macOS：Linux 覆盖 LLVM 21 ~ 23；
  Windows 使用 LLVM 21（官方 `clang+llvm` MSVC 归档），macOS check 为
  LLVM 21、Full test 为 LLVM 23，并通过 `.github/actions/setup-llvm`
  统一安装与配置 `llvm-config`、`LLVM_SYS_*_PREFIX` 与 `opt-<major>`。
  Windows 的加载型测试暂跳过：插件静态链接的 LLVM 副本与宿主
  rustc/opt 的 LLVM 双实例会触发堆损坏，仅运行 lib 单测。
- 新增 GitHub Actions 验证 CI（`.github/workflows/ci.yml`）：rustfmt、LLVM 21 ~ 23
  的 `cargo check --all-targets` / `clippy -D warnings` 与完整测试矩阵（匹配 Rust
  工具链 + `rust-src`）、MSRV 1.92 + LLVM 23 检查以及 rustdoc 构建；不含发布流程。
- 支持 LLVM 21 ~ 23：新增 `llvm21` / `llvm22` / `llvm23` Cargo 特性（默认
  `llvm23`），分别转发到 `llvm-pass` 的对应版本特性；`inkwell` 与匹配的
  `llvm-sys` 互操作层始终启用。构建时必须且只能启用一个 `llvm*` 特性，
  非标准安装路径可通过 `LLVM_CONFIG_PATH` 与 `LLVM_SYS_<ver>_PREFIX` 指定。
- 测试 harness 根据 `LLVM_VERSION_MAJOR` 自动构建匹配版本的插件、选择
  `opt-<major>`、匹配的 Rust 工具链（可用 `OLLVM_TEST_TOOLCHAIN` 覆盖）与独立
  `target` 目录；测试 TOML 使用 `__TEST_TOOLCHAIN__` 占位符自动替换，确保
  `rs2ir` 生成的 IR 与插件 LLVM 主版本一致。
- `[resolve_declare] stub_mem_builtins`（默认 `false`）：直接转发工具链
  `rust-src` 中的原生 `compiler_builtins::mem` 实现，编译为 IR 后以 hidden weak
  定义注入每个 CGU（Windows 目标暂不启用），使解析桩自身依赖的 `bcmp` / `strlen` /
  `memcpy` / `memmove` / `memset` 全部本地化。实测在不启用 `-Z build-std-features` 时，
  解析桩自身依赖的这些符号也会从导入表消失（压测样例上的 `stub_mem_builtins` 用例断言
  `bcmp` / `strlen` / `memcpy` / `memmove` / `memset` 不再作为未定义动态符号
  出现）。要求 nightly + `rust-src`；
  mem IR 在 `target_cache` 下按工具链/目标做磁盘缓存，跨 rustc 进程复用。
- `[resolve_declare] resolve_math_intrinsics`（默认 `false`）：把 `llvm.pow.*` /
  `llvm.exp.*` / `llvm.log.*` / `llvm.sin.*` / `llvm.cos.*` / `llvm.tan.*` 提升为
  普通 libm 声明并生成动态解析跳板，消除后端合法化阶段产生的 `pow` 等未定义符号。
  解析桩默认启用 `sys-auto-open`，普通构建无需额外保留 `-lm`；仅 `-nostartfiles`
  极限场景需要通过 `-lc` 建立 libm → libc 依赖链（见 `docs/zero-import.md`）。
- 零导入 Linux PoC 文档：`compiler-builtins-mem` + `resolve_math_intrinsics` +
  `-nostartfiles` + 自定义 `_start` 可让 std/Tokio 二进制达到 `nm -D` 空输出。
- 新增 `tests/passes/resolve_declare/test_no_import_allow_crt.rs` 与
  `test_no_import_strict_zero.rs`：
  - `allow_crt`：允许 Pass 触及不到的 CRT 符号，验证其余导入全部消除；
  - `strict_zero`：`-nostartfiles` + 自定义 naked `_start`，验证 `nm -D`
    未定义动态符号严格为空。两个用例均校验 demo 的运行期自检，
    用于评估 Pass 是否支撑 shellcode 等极限受限环境。

---

## [0.1.1-rc2] - 2026-12-06

### Added

- 新增 `ResolveDeclare` Pass（配置名 `resolve_declare`，短名 `rd`）：扫描模块中的外部
  函数 / 全局数据声明，批量编译零导入的 `lib-unknown` 动态解析桩，并改写为运行期解析。
  - **原地跳板（主路径）**：非变参强符号外部函数声明原地改写为 `define internal @foo`，
    内部调用解析桩并以 `tail call` 转发全部参数；调用点、`ConstantExpr`、PHI、
    全局函数指针表与 MSVC WinEH funclet 均无需修改。转换时收敛链接属性
    （`internal` / 默认可见性 / 清除 `dllimport` / 隐式 `dso_local`）、剥离
    `nocallback` / `memory(...)` / `speculatable` / `willreturn` / `nosync` / `builtin`
    等失效属性，并透传原调用约定与 Return / 参数 ABI 属性。
  - **指令级替换（兜底）**：外部全局变量、变参函数、`extern_weak` 函数以及带 Comdat /
    `preallocated` / `inalloca` / `immarg` 的声明仍走 `ConstantExpr` 展开 + 块顶解析
    调用 + 操作数替换；无法安全替换的常量级引用会保留原声明。
- `target_func` 新增外部导入声明分类：`SymbolTarget` 按目标三元组归一化 ELF / Mach-O /
  COFF x86 / COFF / Wasm 符号名，`DeclKind` / `DeclScope` 支持在规则中区分
  `import` 与 `definition`，并新增规则级 `level`。
- **BREAKING**：移除 `[target_func.<pass_name>]` 单 Pass 补充配置（`PassTargetConfig`）。
  `target_func` 现在只维护显式选择 / 排除规则；各 Pass 的 `other_pct` / 等级必须在
  自己的配置段（如 `[resolve_declare]`、`[slice_obfuscation]`）中单独设置。
- `ResolveDeclare` 移除 `keep` / `keep_prefixes` / `max_symbols` 配置项；内置运行时
  保留表仍由 `enable_builtins` 控制。
- `ResolveDeclare` 新增**解析桩自递归保护**：解析桩被链接进宿主模块后，其自身依赖的
  外部符号（`open` / `read` 等）与宿主模块同名声明合并，必须整体排除在本轮改写之外，
  否则会形成 `_llvm_resolve → lib_unknown::resolve → _llvm_resolve` 的无限递归。
  该问题由新增的 Cargo 端到端测试（`cfg(unix)` / `cfg(windows)`）发现并覆盖。
- `ResolveDeclare` 默认只解析 C ABI 外部声明并跳过 `dso_local` 声明，避免把同一链接
  单元内其他 CGU / 静态库的 Mangled 符号误判为动态导入；可通过显式 `target_func`
  规则、`resolve_mangled_imports` 与 `resolve_dso_local` 扩大覆盖范围。
- `rs2ir` 新增 `resolve_sym_multi`，解析桩可对同一符号依次尝试平台归一化名与 ABI
  修饰名（如 `foo` / `_foo@12`），并内置无锁 `AtomicPtr` 缓存与多档字符串混淆。
- `SliceObfuscation` 新增 `level = 0`：使用传统 `CasualX/obfstr` 的 `obfbytes!`。
  宽元素在生成边界按小端字节传入，解密后恢复为目标元素类型；`1..=3` 继续使用 `obfstr2`。
- `[rust_toolchain] target_dir` 现在必须是绝对路径，支持 POSIX、Windows 盘符与 UNC；
  相对路径会回退为临时目录下的 `albedollvm/target_YYYY_MM_DD`，避免 Cargo 在各依赖库目录展开缓存。

### Changed

- 抽出 `src/utils/ir_rewrite.rs` 共享 IR 改写工具集（Use 遍历、操作数替换、
  `ConstantExpr` 展开、PHI 前驱可插桩点判定、WinEH funclet pad 映射与带
  `"funclet"` operand bundle 的调用构建），`slice_obfuscation` 与 `resolve_declare`
  复用同一实现，消除了两个 Pass 之间约 800 行重复代码。
- `resolve_declare` 新增 Cargo 端到端测试（`cfg(unix)` / `cfg(windows)`）：差分对比
  动态未定义符号表（自实现 ELF64 `.dynsym` 与 PE32/PE32+ 导入目录解析），
  并校验解析桩 / 跳板 ABI 的运行期正确性。

---

## [0.1.1-rc1] - 2026-11-29

### Added

- 新增 `SliceObfuscation` Pass（配置名 `slice_obfuscation`，短名 `so`），基于规则匹配
  LLVM IR 中的常量数组，并调用 `obfstr2` 在编译期生成解密逻辑。
  - 支持三级混淆强度（`level = 1..=3`），规则可分别指定等级。
  - 支持三种预筛方式（互斥）：字符串子序列 `substr`、Base64 字节子序列
    `subb64`、元素数组 `subarr`；可叠加 `regex` 精确匹配。
  - 支持 `exclude = true` 排除规则，以及 `other_pct` / `other_level` 对未命中规则的
    8-bit 常量数组按概率抽样混淆。
- 新增 `SliceObfuscation` 的两种解密驻留方式：
  - **Lazy 静态堆模式**：解密函数签名为 `fn() -> *const {ty}`，使用 `OnceLock`
    将结果驻留于静态堆缓冲区。
  - **非 Lazy 栈模式**：解密函数签名为 `fn(out_buf: *mut {ty}, buf_len: usize) -> i32`，
    在调用点所在函数入口分配栈缓冲区并解密；按单函数 `stack_budget`
    以“混淆等级 / 字节长度 / 引用次数”为优先级贪心分配预算。
- 新增 `[slice_obfuscation]` 配置段及 `[[slice_obfuscation.rules]]` 规则数组
  （支持单数别名 `[[slice_obfuscation.rule]]`），支持 `stack_budget`、`other_pct`、
  `other_level` 等参数，并对长度区间、混淆等级、预筛方式和正则做启动期校验。
- 新增 `rs2ir` 子系统，用于将 Rust 源码动态编译为 LLVM IR：
  - 按 `[rust_toolchain]` 调用 `cargo +<toolchain> rustc`，支持 `--target`
    与自定义 `--target-dir`。
  - 支持 `talc` / `libc` / `std` 三种临时单元内存分配器，`talc` 堆大小可配置。
  - 复用 `target_cache` 与按分配器区分的 `Cargo.lock` 缓存，降低重复依赖解析开销。
  - 使用 PID、原子序号与随机数生成唯一临时工程，配合 RAII 守卫清理源码、
    IR 与编译产物；串行化缓存读写以避免并发文件系统竞态。
- 新增 `[rust_toolchain]` 配置段，支持 `toolchain`、`target`、`target_dir`
  （别名 `build_dir`）、`allocator`、`talc_heap_size`（别名 `heap_size`）。
- 新增 `base64` 与 `memchr` 依赖，分别用于规则字节串解码和 SIMD 子串/符号扫描。
- 新增 `tests/test_slice_obfuscation.rs` 与 `tests/demo/src/bytes.ll`，覆盖规则匹配、
  排除规则、PHI 节点替换、共享常量保留、`other_pct` 抽样、Pass 禁用及 Cargo 端到端验证；
  `tests/demo/atest` 增加 `--check-so` 运行时自检。

### Changed

- `so` Pass 的对外命名统一为 `slice_obfuscation` / `SliceObfuscation`：Pass 注册名、
  配置段名、结构体名与源文件名保持一致，短名统一为 `so`（与 `rl` / `rp` 风格对齐）；
  规则预筛键名统一为 `substr` / `subb64` / `subarr`，测试、示例配置与文档同步更新。
- `RemoveLeak` 的规则编译与校验从 Pass 运行时迁移至配置 `finalize()` 阶段：
  统一处理空规则名、`min_len`、无效 `max_len`、空正则和正则编译失败等场景，
  并使用 `memchr::memmem::Finder` 预构建 SIMD 子串搜索器、预编译字节正则。
- `RemoveLeak` 会根据最短预筛子串自动收紧 `min_len`，减少无效扫描；
  `[[remove_leak.rules]]` 现支持单数别名 `[[remove_leak.rule]]`。
- `TargetFunc` 符号解析改用 `memchr` / `memmem` / `memchr2` / `memrchr` 进行
  SIMD 扫描，降低大规模符号匹配开销；`[[target_func.rules]]` 现支持单数别名
  `[[target_func.rule]]`。
- 内部文件 `src/utils/conf/func.rs` 重命名为 `src/utils/conf/target_func.rs`，
  配置键 `[target_func]` 保持不变。
- `RustRemovePanic` 完成日志由 `debug` 级别调整为 `info`，便于在常规构建日志中
  确认 panic 函数清理与调用阻断结果。
- 测试工具统一将 `stderr` 合并到日志输出并启用彩色日志，便于失败时定位；
  `tests/demo/atest` 关闭 `strip = "symbols"` 并移除独立 workspace 声明，
  以适配端到端字节串检测。
- `Cargo.toml` 新增 `[profile.release]`：关闭调试信息、启用 LTO 与单 codegen unit，
  缩减插件体积并提升运行效率。

### Fixed

- 修复测试执行失败时仅输出 `stdout`、遗漏 `stderr` 诊断信息的问题。

### Security

- `[rust_toolchain]` 对 `toolchain`、`target`、`target_dir` 与 `talc_heap_size`
  做严格校验与安全回退，拒绝非法参数及 `..` 等路径穿越片段。
- `rs2ir` 在临时编译单元中清除 `RUSTFLAGS`、`RUSTC`、`RUSTC_WRAPPER` 等宿主环境变量，
  并使用独立临时目录，避免外部构建配置污染生成的 IR。

---

## [0.1.0] - 2026-11-22

### Added

- 首个公开版本：以 `cdylib` 形式提供 LLVM 树外 Pass 插件。
- `RemoveLeak`（`rl`）Pass：清理字符串常量中的主目录、Rust 标准库构建路径、
  源码路径、panic / backtrace 提示与 Tokio 运行时指纹。
- `RustRemovePanic`（`rp`）Pass：移除 Rust panic 函数体与直接调用点，
  支持 `trap` / `exit` 终止模式。
- 基于 TOML 的配置加载与合并机制，支持 `OLLVM_CONFIG`、工作目录 `ollvm.toml`
  及内置默认值。
- IR 级测试与 Cargo 端到端测试框架，覆盖同步与 Tokio 异步控制流。

---

[Unreleased]: https://github.com/AlbusPhos/albedollvm/compare/v0.1.1-rc4...HEAD
[0.1.1-rc4]: https://github.com/AlbusPhos/albedollvm/compare/v0.1.1-rc3...v0.1.1-rc4
[0.1.1-rc3]: https://github.com/AlbusPhos/albedollvm/compare/v0.1.1-rc2...v0.1.1-rc3
[0.1.1-rc2]: https://github.com/AlbusPhos/albedollvm/compare/v0.1.1-rc1...v0.1.1-rc2
[0.1.1-rc1]: https://github.com/AlbusPhos/albedollvm/compare/b8f54ae0c3b4c7c13a7ca7f3472062d72522da0a...v0.1.1-rc1
[0.1.0]: https://github.com/AlbusPhos/albedollvm/commit/b8f54ae0c3b4c7c13a7ca7f3472062d72522da0a
