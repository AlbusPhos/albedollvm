# 贡献指南

本文件规定 Albedollvm 的本地验证、新增 Pass 落点、测试/配置/代码约定与提交流程。

- 用户向文档（Pass 行为、配置、构建、零导入、测试体系、项目结构）：[docs/](docs/passes/README.md) 与 [README.md](README.md)
- 变更记录与破坏性标注：[CHANGELOG.md](CHANGELOG.md)
- 符号白名单资产：[assets/symbols/README.md](assets/symbols/README.md)

项目处于 `0.x` 实验阶段：次版本可包含破坏性改动，但必须相对最近已发布版本在 CHANGELOG 中标注 **BREAKING**（未发布新功能的内部迭代不在此列，见 §2.1 发布基线原则）。许可证为 MPL-2.0。

## 1. 环境与本地验证

LLVM 主版本通过互斥 Cargo 特性选择（必须且只能启用一个），默认 `llvm23`：

| Cargo 特性 | LLVM | llvm-sys 前缀 | CI 钉版测试工具链 |
|---|---|---|---|
| `llvm21` | 21 | `LLVM_SYS_211_PREFIX` | `1.92.0`（= MSRV） |
| `llvm22` | 22 | `LLVM_SYS_221_PREFIX` | `nightly-2026-04-02` |
| `llvm23` | 23 | `LLVM_SYS_231_PREFIX` | `nightly-2026-12-05` |

- 插件、宿主 `rustc` 与 `opt-<major>` 的 LLVM 主版本必须一致，当前绑定版本见 `llvm_pass::LLVM_VERSION_MAJOR`；非标准 LLVM 安装路径需同时指定 `LLVM_CONFIG_PATH` 与对应 `LLVM_SYS_*_PREFIX`（示例见 [docs/building.md](docs/building.md)）。
- 构建：`cargo build --release`（默认 llvm23）；切换版本用 `--no-default-features --features llvm<XX>`；`llvm*-link` 是链接模式，仅用于独立进程混淆 / 下游项目，不可用于加载进宿主 `rustc` / `clang` / `opt` 的插件。
- `rs2ir` 被 `slice_obfuscation`、`resolve_declare`、`control_flow_entanglement`（谓词桩）、`control_flow_flattening`（PRNG helper）、`anti_disassembly`（模板）使用，要求 `[rust_toolchain] toolchain` 的 LLVM 主版本与插件一致；`stub_mem_builtins` 与需要 `-Z build-std` 回退的场景（目标标准库未安装或设置 `OLLVM_TEST_FORCE_BUILD_STD=1` 时启用；CI 的 Linux LLVM 21 任务保留全量 build-std 覆盖）还要求匹配工具链安装 `rust-src`（`stub_mem_builtins` 等内部编译路径会注入 `RUSTC_BOOTSTRAP=1`，stable 工具链亦可），缺组件时测试会提前失败并提示 `rustup component add rust-src`。未包含 `__TEST_TOOLCHAIN__` 占位符的纯 IR 测试不依赖匹配工具链；包含占位符的 IR 测试在展开配置时会探测并要求存在 LLVM 主版本匹配的工具链（其中调用 `rs2ir` 且触发 `-Z build-std` 回退的用例同样需要 `rust-src`）。
- 工具链探测：`OLLVM_TEST_TOOLCHAIN` 优先级最高并校验 LLVM 主版本；未设置时由 `tests/common/toolchain.rs` 自动探测。
- 平台限制：macOS **不要**设全局 `DYLD_LIBRARY_PATH`（`build.rs` 已写 LLVM rpath，避免干扰宿主 rustc）；原生 Windows 宿主无法加载插件：不链接 LLVM 时 Windows 没有未解析符号解析机制，LLVM 符号无法解析；静态链接 LLVM 时插件内的 LLVM 副本与宿主 `rustc` / `clang` / `opt` 自带的 LLVM 构成双实例，会造成对象所有权与堆损坏。原生 Windows 任务仅运行 `cargo test --lib`（CI 使用 `llvm21-link` 满足 Windows 链接，不代表支持加载）；Windows 目标产物的测试由 Linux / macOS 交叉测试与 WSL2 CI 任务（`albedollvm_wsl2` cfg，WSL2 内构建、真实 Windows 运行）覆盖；`llvm*-link` 保留给独立进程混淆 / 下游项目使用。用户工程从 Linux / macOS / WSL2 交叉编译到 Windows 的步骤见 [docs/cross-compile-windows.md](docs/cross-compile-windows.md)。
- Linux → Windows 交叉编译运行测试依赖 `wine` / `wine64` 与 MinGW-w64 链接器 `x86_64-w64-mingw32-gcc`（Debian / Ubuntu：`sudo apt-get install -y wine wine64 gcc-mingw-w64-x86-64`）；macOS → Windows 交叉编译测试依赖 Homebrew `mingw-w64` 与 Gcenx 提供的 x86_64 Wine（Homebrew 的 `wine-stable` cask 自 2026-09-01 起因 Gatekeeper 校验失败被禁用，`--no-quarantine` 已移除），Apple Silicon 还需 Rosetta 2。两类用例的目标三元组均为 `x86_64-pc-windows-gnu`，非对应平台通过文件级 `#![cfg(...)]` 跳过；CI Linux 任务安装 Wine / MinGW-w64，macOS 任务安装 `mingw-w64`、Rosetta 2 与 Gcenx Wine。

本地分级验证（改动越靠近 Pass 本体或共享 `ir_utils`，验证层级越高）：

| 层级 | 命令 | 依赖 |
|---|---|---|
| L0 | `cargo fmt --all -- --check`；`cargo xtask symbols check`；`cargo test -p xtask --locked`；`cargo clippy -p xtask --all-targets --locked -- -D warnings`；依赖或 `deny.toml` 变更时执行 `cargo deny check` | stable |
| L1 | `cargo check --all-targets --no-default-features --features llvm<XX> --locked`；`cargo clippy --all-targets --no-default-features --features llvm<XX> --locked -- -D warnings`；`RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --no-default-features --features llvm23 --locked` | LLVM `<XX>` |
| L2 | `cargo test --test <pass>_<layer>_<scenario>` | 按用例层 |
| L3 | `OLLVM_TEST_TOOLCHAIN=<钉版> cargo test --no-default-features --features llvm<XX> --locked` | 匹配工具链 + `rust-src` |

- CI 在 push / PR 到 `main` 时执行 `fmt`、`symbols`、`cargo deny check`（`deny.toml`：advisories / bans / licenses / sources）、LLVM 21~23 的 `check` + `clippy`、完整测试矩阵、MSRV（`1.92.0` + `llvm21`）与 `docs`。
- 所有 push（含 `main`）与 PR 的提交信息包含 `[TEST_PASSES pass1,pass2]` 时，`test` 矩阵只运行对应 Pass 的集成测试（目录名或短名 `rl`/`rp`/`so`/`rd`/`bbs`/`cfe`/`cff`/`ad`/`mba`/`ae`）；无标记或手动触发仍运行全量测试，定向模式不运行 `--lib` 与 `tests/toolchain_rules.rs`。本地预览：`cargo xtask ci-test-plan --message "[TEST_PASSES <pass>]"`。
- 测试调试：`cargo test --test <name> -- --nocapture`；`OLLVM_TEST_TARGET=<triple>` 覆盖目标三元组。

## 2. 新增 Pass 与测试落点

### 2.1 强制落点与同步项

新增 `snake_case` 命名的 Pass `<pass>` 必须完成以下四项，缺一不可：

| # | 位置 | 必须动作 |
|---|---|---|
| 1 | `src/passes/<pass>.rs` + `src/passes/mod.rs` | 实现 `ModulePass`；定义 `PASS_NAME: &str`（可见性不限）并由 `name()` 返回；声明模块 |
| 2 | `src/utils/conf/<pass>.rs` + `src/utils/conf.rs` | 配置结构体（`#[serde(default)]` + 手写 `Default`）；字段挂载到 `OllvmConfig`；有校验则实现 `finalize()` 并登记进 `OllvmConfig::load()` |
| 3 | `tests/passes/<pass>/` | 建立独立测试目录（结构见 §2.2） |
| 4 | `Cargo.toml` | 为每个测试文件显式注册 `[[test]]`，`name = <pass>_<layer>_<scenario>`，全局唯一 |

同步项（缺任一项视为未完成）：

- `src/lib.rs` 的 `register_module_pipeline_parsing_callback` 注册长名与短名两路；
- `ollvm.toml` 增加示例配置段；新增 `docs/passes/<pass>.md` 并在 `docs/passes/README.md` 与 `README.md` Pass 一览表中登记；`CHANGELOG.md` 的 `[Unreleased] → Added` 记录新增 Pass。

按改动类型同步文档与注册项：

| 变更类型 | 必须同步的文件 |
|---|---|
| 新增 / 删除 Pass | 上表落点 + `src/lib.rs`、`docs/passes/`、`docs/passes/README.md`、`README.md`、`ollvm.toml`、`CHANGELOG.md` |
| 新增 / 改名 / 删除配置字段 | `ollvm.toml`、`docs/configuration.md`、`docs/passes/<pass>.md`、`CHANGELOG.md`（仅相对最近已发布版本的破坏性改动标 **BREAKING**） |
| 新增 / 删除测试文件 | `Cargo.toml` 的 `[[test]]`；涉及目录结构时同步 `docs/architecture.md` / `docs/testing.md` |
| 用户可见变换行为调整 | `CHANGELOG.md` `[Unreleased]`（按 `Added` / `Changed` / `Fixed` / `Security` 分类；仅相对最近已发布版本的破坏性改动标 **BREAKING**），并更新对应 `docs/passes/<pass>.md` |
| 符号白名单抓取流程调整 | `assets/symbols/README.md`、`docs/passes/resolve_declare.md`、`CHANGELOG.md` |

> **发布基线原则（CHANGELOG 与用户向文档）**：所有对外契约判定均以**最近一次已发布版本（git tag，含预发布 tag）**为基线，而非 `[Unreleased]` 期间的任意单次提交。
>
> - **CHANGELOG 整合与 `BREAKING`**：所有用户可见的功能增删、配置改动与 Bug 修复必须写入 `[Unreleased]`（纯内部代码整理、CI 脚本或格式化调整可省略）。同一未发布周期内对**尚未随任一 tag 发布过的新功能 / 新配置 / 新 Pass** 的多次调整、改名或破坏性改写，必须在发版前合并收敛为最终对外态，**不按提交粒度堆叠**，也**不标注 BREAKING**。仅当改动破坏了**已发布版本**中的配置、CLI、行为或公开接口时才标 **BREAKING**。若当前周期已发布 `alpha` / `beta` / `rc` 预发布 tag，针对下一个预发布版的说明可相对上一预发布版标注 **BREAKING**；但发布正式版时，其版本节仍须相对上一正式版重新整合，预发布期间首次加入的功能按最终态归入 `Added`，不标 **BREAKING**。
> - **用户向文档禁写“幽灵说明”**：`docs/`、`README.md` 与 `ollvm.toml` 示例及注释只描述当前最终态，以及面向**已发布版本升级者**的必要迁移信息（须能在对应已发布 tag 中找到旧行为）。严禁写入未发布中间态的历史痕迹（如“原字段名为 `foo`”“此前提交曾使用 `bar` 语义”“已移除旧选项（仅存在于未发布提交）”等迁移说明、废弃提示或变更流水账），避免误导用户以为存在历史兼容负担。
> - **已发布版本日志不可改写**：已随 tag 发布的版本节是历史记录，除非发现内容与对应 tag 的实际历史版本不一致（事实漂移）需要更正，否则不得修改；后续测试夹具 / 包名 / 路径重命名不得回填到历史版本节。

各 Pass 的 `ModulePass::name()` 与日志标签统一使用 PascalCase（如 `ResolveDeclare`、`BasicBlockSplit`）；配置段、`-C passes` 长名与 `target_func` 规则中 `passes` 表的键统一使用 snake_case（如 `resolve_declare`、`basic_block_split`），并与日志展示名解耦。TOML 键名 `passes`（别名 `pass`）的值为 Pass 名到专有配置表的映射，如 `passes = { resolve_declare = { level = 3 } }`，空表或省略表示全部 Pass 通配。新接入 Pass 的规则键须为 snake_case，并须在 `PassRule` 枚举中注册对应专有配置结构，避免未知名被静默接受。

### 2.2 测试目录与硬性规则

```text
tests/passes/<pass>/
├── demo_cargo/              # 最小 Cargo 工程：name = "demo"，含空 [workspace] 表，提交 Cargo.lock
│   ├── Cargo.toml
│   ├── Cargo.lock
│   └── src/main.rs
├── demo_llvm_ir/            # 最小 LLVM IR 样本（按场景拆文件）
├── test_ir_disabled.rs      # 推荐：禁用时跳过且 IR 保持不变（当前除 rust_remove_panic 外各 Pass 均提供）
├── test_ir_<scenario>.rs    # IR 级场景测试
├── test_cargo_e2e.rs        # 必选：demo_cargo 编译 + 运行期自检通过
├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs  # 可选：Linux 交叉编译 Windows + Wine 运行
├── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs  # 可选：macOS 交叉编译 Windows + Wine 运行
├── test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_e2e.rs     # 可选：WSL2 交叉编译 Windows + 真机运行
├── test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_stress.rs  # 可选：WSL2 压测交叉编译 Windows + 真机运行
├── test_cargo_stress.rs     # 必选：stress_cargo 在 gate profile 下全部检查项通过
└── support.rs               # 可选：多个用例共享构建配置时使用
```

1. **单个 `.rs` 测试文件只包含一个 `#[test] fn run()`**；多场景必须拆成独立文件。
2. 文件名固定 `test_<layer>_<scenario>.rs`，Cargo 目标名为 `<pass>_<layer>_<scenario>`；`layer` 以 `ir` / `cargo` 为主（可按专项目标扩展，如 `no_import`）。
3. 测试文件开头固定引入 harness：
   ```rust
   #[path = "../../common/mod.rs"]
   mod common;
   ```
   （顶层 `tests/toolchain_rules.rs` 使用 `#[path = "common/mod.rs"]`。）
4. 场景配置 TOML 就近内联为 `r#"..."#`；需要探测工具链时填写 `toolchain = "__TEST_TOOLCHAIN__"` 占位符。harness 仅在检测到该占位符时探测本机工具链，保证未使用 `rs2ir` 的纯 IR 测试在无匹配工具链的机器上仍可独立运行；包含占位符的 IR 测试会要求存在 LLVM 主版本匹配的工具链。
5. IR 级测试统一调用 `common::run_opt("<pass>", "<sample>.ll", "<短名>,verify", toml)`；平台专属用例使用文件级门控（如 `#![cfg(target_os = "linux")]`）。
6. 构建、运行与符号解析等公共能力统一调用 `tests/common/mod.rs`，禁止在单个测试文件内重复实现；同一配置组合必须保持固定 `suite_tag`，避免缓存失效导致重复编译标准库。
7. `demo_cargo` 只写验证该 Pass 效果所需的最小代码；通用语言特性与运行时语义回归统一交给 `tests/samples/stress_cargo`。

`Cargo.toml` 注册规范（按 Pass 分组并保留分隔注释）：

```toml
# ---- slice_obfuscation ----

[[test]]
name = "slice_obfuscation_cargo_e2e"
path = "tests/passes/slice_obfuscation/test_cargo_e2e.rs"
```

> **防呆**：漏写 `[[test]]` 不会编译报错，但 CI 会静默跳过该测试。新增测试后务必运行 `cargo test --test <name>` 确认目标可被发现；`cargo xtask ci-test-plan` 也会校验测试文件与 `Cargo.toml` 注册的一致性。依赖变更必须同步更新 `Cargo.lock`（CI 全程使用 `--locked`）。

## 3. 测试与日志契约

详细测试体系、工具链探测与常用命令见 [docs/testing.md](docs/testing.md)。

| 测试层 | 存放位置 | 核心职责 |
|---|---|---|
| IR 级 | `demo_llvm_ir/` + `test_ir_*.rs` | 验证 IR 变换形态、跳过条件、配置开关 |
| Cargo 效果 | `demo_cargo/` + `test_cargo_e2e.rs` | 验证编译期与运行期可见效果（擦除/解密、panic 终止、导入表收敛等） |
| 交叉编译 | `demo_cargo/` + `test_cargo_cross_{linux,macos}_x86_64-pc-windows-gnu.rs` | 验证 Linux / macOS → Windows（`x86_64-pc-windows-gnu`）交叉编译，通过 Wine 运行；部分用例另做 PE 静态断言 |
| WSL2 交叉运行 | `demo_cargo/` / `stress_cargo` + `test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_{e2e,stress}.rs` | 验证 WSL2（Linux 宿主）中加载插件、交叉编译 Windows GNU 产物，并经 interop 在真实 Windows 上运行 |
| 语义压测 | `tests/samples/stress_cargo` + `test_cargo_stress.rs` | 验证不破坏程序语义（控制流与 PHI、并发与 TLS、原子操作、FFI、C++ FFI 桥接、内联汇编、SIMD、unwind、正则与压缩、本地 HTTP 服务、内嵌字节码 VM/解释器） |

- `stress_cargo` 使用 `gate` profile（`opt-level = 3` + fat LTO + 单 CGU + `panic = "unwind"`）；默认开启 `panic-probes`，剥离 panic 机制的 Pass（如 `rust_remove_panic`）压测时须通过 `--no-default-features` 关闭。
- 共享能力统一通过 `tests/common/mod.rs` 调用（路径解析、插件构建、`run_opt`、e2e / stress 构建与运行、符号解析、工具链探测），禁止在单个测试文件中重复实现。
- **日志断言契约**：Pass 的关键日志文案与统计口径属于测试契约，修改时必须同步更新对应断言；新增 Pass 至少输出“配置禁用时的跳过日志”与“变换完成时的统计摘要日志”两类可断言日志；断言统一使用 `logs.contains(...)`，避免依赖整行精确匹配。
- 平台专属用例使用文件级 `#![cfg(...)]` 门控；不得为了“强行通过 CI”而削弱断言或静默跳过核心检查；主动跳过的复杂 IR 形态必须在代码注释与文档中明确记录原因。

## 4. 代码与配置规范

### 4.1 配置项

- 顶层 Pass 配置结构体统一使用 `#[derive(Debug, Clone, Deserialize)]` + `#[serde(default)]` + `deny_unknown_fields` 拒绝未知字段，默认值写在手写 `impl Default` 中；仅含 `Option` 字段的规则覆盖配置可 `#[derive(Default)]`；列表项规则配置（如 `SliceRuleConfig` / `LeakRuleConfig`）同样应使用结构级 `#[serde(default)]` + `deny_unknown_fields` + 手写 `Default`，禁止新增 serde 字段级缺省函数。
- 参数校验与归一统一放在 `finalize(&mut self)`：**只 `pwarn!` 并就地修正**（截断或回退默认值），禁止 panic；当 `enabled == false` 时应提前返回。凡实现 `finalize()` 的配置模块，必须在 `OllvmConfig::load()` 的初始化链中显式调用。
- 接入 `target_func` 规则引擎时：`exclude = true` 的排除规则优先于启用规则；未命中任何规则时返回 `Abstain`，交由 Pass 自身的 `other_pct` 概率参数决定；`scope` 支持 `any`（默认）/ `import` / `definition` / `unspecified`（别名 `unknown` / `plain`）；Pass 专有规则配置通过 `PassRule` 枚举包装并在 `TargetFuncConfig::finalize()` 中校验（例如 `resolve_declare.level` 有效范围 `0..=3`，越界值截断为 `3`）。
- 概率类字段统一使用 `u8` 百分比并在 `finalize()` 中截断至 `100`；预算类字段需明确上限与作用域语义（单函数 / 单基本块 / 单控制流边）。
- 删除或重命名**已发布版本中存在**的配置字段属于破坏性变更：`0.x` 阶段不保留废弃兼容层，但必须相对最近已发布版本在 `CHANGELOG.md` 中显式标注 **BREAKING**。若字段仅在当前 `[Unreleased]` 周期内新增且尚未随任一 tag 发布，直接就地修改并同步更新 `ollvm.toml`、文档与 `[Unreleased]` 条目为最终态，不标 **BREAKING**，也不在用户向文档中保留原名或迁移说明（见 §2.1 发布基线原则）。临时调试用环境变量开关不得作为正式配置接口，合并前必须清理或收敛为 `ollvm.toml` 中的正式配置项。

### 4.2 文件头、格式化与静态检查

- 所有 `.rs` 源文件顶部必须包含 MPL-2.0 SPDX 许可证头，空一行后以仓库相对路径注释标注文件（如 `// src/passes/<pass>.rs`）；完整模板见任意现有源文件。`tests/samples/stress_cargo` 作为模拟用户工程的压测夹具，允许用一行中文描述替代路径注释。
- 提交前执行 `cargo fmt --all`（仓库采用 `rustfmt` 默认风格，**不要**在功能 PR 中新增或修改 `rustfmt.toml`）；`cargo clippy --all-targets -- -D warnings` 与 `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` 必须零警告通过。
- 禁止随意添加 `#[allow(...)]` 压制警告（`src/lib.rs` 顶层已有 `#![allow(unused)]`，子模块内勿重复堆叠）。

### 4.3 unsafe、Pass 与 IR 改写契约

- **安全封装优先**：优先使用 `inkwell` 安全封装，仅在其未暴露所需能力时再调用裸 `llvm-sys` 接口；每个 `unsafe` 块前必须用中文注释写明安全前提（LLVM 对象所属上下文与生命周期、指针非空与类型匹配、不会破坏 `LLVMContext` 常量池或唯一化表等）。涉及常量池修改、`GlobalValue` 替换、PHI 节点重构或 `ConstantExpr` 展开时，务必参照 `src/passes/resolve_declare.rs` 与 `src/utils/ir_utils/rewrite/` 的既有实现与安全注释。
- **`PreservedAnalyses` 契约**：凡修改了函数控制流图（CFG）、指令序列或全局符号定义的 Pass，必须准确返回 `PreservedAnalyses::none()`（或仅声明确实未受影响的分析集），防止下游 LLVM Pass 复用过期的 `DominatorTree`、`LoopInfo` 或 `MemorySSA`。
- **`ir_utils` 复用边界**：跨模块链接与符号绑定统一走 `src/utils/ir_utils/link.rs`，指令/常量/PHI 改写统一走 `src/utils/ir_utils/rewrite/`，Pass 专用运行期桩源码模板统一走 `src/utils/ir_utils/stubs/`，Rust→IR 编译与缓存编排统一走 `src/utils/ir_utils/rs2ir/`，避免在单个 Pass 内重复实现底层 IR 改写逻辑。
- **集合遍历顺序与随机化边界**：严禁直接依赖 `HashMap` / `HashSet` 的随机迭代顺序生成基本块、指令序列或新符号名称；涉及影响 IR 布局的集合遍历时，统一使用有序容器（如 `BTreeMap` / `Vec`）或确定性排序，避免同一构建进程内因哈希随机种子产生不可控漂移。注意：项目**不追求也不保证可复现构建**，各 Pass 允许使用显式随机源进行多态随机化，相同输入与配置的两次构建可以生成不同的 IR 与二进制产物。

### 4.4 日志与注释

- 日志统一使用 `pdebug!` / `pinfo!` / `pwarn!` 宏，并携带规范的 `TAG` / `PASS_NAME` 标签；关键日志文案属于测试契约（见 §3）。
- 代码注释与文档使用简体中文编写，标识符、CLI 命令、配置键名与日志关键字保持英文原样。
- 注释只保留读代码无法自行获得的信息：不变量与安全前提、外部约束（LLVM / 目标平台 / 上游库特殊行为，以及“为什么不能换一种写法”）、会复发的坑（触发条件 + 后果）、非显然的取舍。必须删除复述代码“是什么”的内容、过程性叙述、已被代码取代的历史方案、可从 `git log` / `CHANGELOG.md` 查到的变更记录、注释掉的旧代码，以及没有触发条件与处理计划的 `TODO` / `FIXME`。
- 单条注释以 3~5 行为限：`//` 写当前语句/块的不变量与原因，`//!` 写模块职责 + 关键约束 + 相关模块/配置段指针，`///` 写公开契约（参数与返回值语义、panic/错误行为、`unsafe fn` 安全前提、使用限制）；背景推导、设计演进与实验数据等长内容放 `docs/` 或 `README.md`。存量较长注释不要求回改，新增或修改的注释必须遵循本原则，触碰旧文件时顺手精简所改段落。

## 5. 开发节奏与提交/PR

功能开发按三阶段递进，**推荐一阶段一 PR**，避免将高风险边界扩展混入初始实现：

| 阶段 | 目标与必备交付 | 合并验收 |
|---|---|---|
| 1 能实现 | 先编写 `demo_llvm_ir` 与 `demo_cargo` 锚定预期输入输出，再实现 Pass；完成 §2.1 全部落点与同步项；交付至少一个 `test_ir_<scenario>` + `test_cargo_e2e`（推荐同时提供 `test_ir_disabled`）；配置仅暴露跑通核心路径所需的最小字段；CHANGELOG 只客观描述已实现效果，不承诺对抗强度或全语法覆盖 | 新增测试目标全绿；`fmt` 与 `clippy -D warnings` 零警告 |
| 2 稳定 | 交付 `test_cargo_stress`（`stress_cargo` 在 `gate` profile 下全部通过）；补齐边界 IR 用例（空/仅声明函数、复杂 PHI、`ConstantExpr`、共享常量、Comdat、WinEH funclet、变参、超大函数、`invoke`/`landingpad`、`musttail` 等）；至少在当前与另一 LLVM 主版本各跑一次全量测试，三特性 `check`/`clippy` 零警告且 `doc -D warnings` 通过；跳过形态写注释与文档；每个 Bug 修复配最小回归测试 | CI 全矩阵通过；无无理由 `#[allow]`、无遗留临时调试开关 |
| 3 扩展 | 每轮只扩展一个正交维度（`level`、`other_pct`、预算上限、平台/符号覆盖、LLVM 主版本）；配置项变更同步默认值、`finalize()`、`ollvm.toml`、`docs/configuration.md`、`docs/passes/<pass>.md` 与 CHANGELOG（仅相对最近已发布版本的破坏性改动标 **BREAKING**，见 §2.1 发布基线原则）；符号扩展须写明数据源并通过 `cargo xtask symbols check`；LLVM 版本扩展须同步 Cargo 特性、`LLVM_SYS_*_PREFIX`、CI 矩阵与 `tests/common/toolchain.rs`；每轮完整重跑阶段 2 全部压测与边界用例，不得降低既有断言强度 | 阶段 2 全量回归通过 + 文档同步 |

**Commit Message**：英文 Conventional Commits，坚持单一主题（不要将全局格式化、CI 调整与功能开发混杂）；破坏性配置或接口变更（**仅限破坏已发布版本中的既有契约**）在 type/scope 后加 `!`（或附 `BREAKING CHANGE:` footer），并与 `CHANGELOG.md` 保持一致。调整 `[Unreleased]` 期间尚未随任一 tag 发布过的新功能 / 新配置时**不要**加 `!` 或 `BREAKING CHANGE:`，直接使用 `feat(...)` / `refactor(...)` / `fix(...)`：

```text
feat: add ControlFlowEntanglement pass with opaque-predicate guarded edges
feat(conf)!: rename slice_obfuscation legacy threshold field
```

**PR 描述**须说明：
1. 改动动机与影响范围（涉及哪些 Pass、配置段、共享 `ir_utils` 或符号资产）；
2. 本地验证层级、实际执行命令与 LLVM 版本；
3. 三层测试覆盖情况（IR 级 / Cargo e2e / 压测，未覆盖层说明原因）；
4. 文档与配置同步情况（`ollvm.toml`、`README.md`、`CHANGELOG.md`）及 **BREAKING** 声明与迁移说明（如适用；仅相对最近已发布版本）。

**合并前自查**：
- [ ] 新 Pass 四个落点 + `lib.rs` 长短名 + 示例配置 + README + CHANGELOG 齐全
- [ ] 测试单文件单 `#[test] fn run()`，`[[test]]` 已注册且 `cargo test --test <name>` 可发现
- [ ] `fmt` / `clippy -D warnings` / `doc -D warnings` 零警告；无无理由 `#[allow]`、无遗留临时调试环境变量开关
- [ ] 新增 `unsafe` 有安全前提注释；影响 IR 布局的遍历不依赖 `HashMap` 随机顺序（项目不保证可复现构建，显式随机化不受限）；Pass 正确返回 `PreservedAnalyses`
- [ ] 关键日志文案与统计口径同测试断言一致；测试夹具与示例配置只用假密钥与虚拟路径
- [ ] 用户可见变更已写入 CHANGELOG；**BREAKING** 与 `!` 仅用于相对最近已发布版本的破坏性变更，未发布新功能的多次迭代已收敛为最终态
- [ ] `docs/`、`README.md` 与 `ollvm.toml` 只描述当前最终态，未遗留未发布中间态的“旧名 / 曾行为 / 迁移提示”等幽灵说明

**发版前收口**（打 tag 前执行）：
- [ ] 通读 `[Unreleased]`，合并同一新功能 / 新配置 / 新 Pass 的中间条目，删除只属于未发布实现的调试或修复记录，按最终对外态重写
- [ ] 逐条核对 **BREAKING**：仅保留相对目标基线（正式版相对上一正式版；预发布版相对上一预发布版）真正破坏既有契约的变更
- [ ] 检查 `docs/`、`README.md` 与 `ollvm.toml` 无未发布中间态幽灵说明
- [ ] 将 `[Unreleased]` 移至新版本节（更新日期与版本号），保持空的 `[Unreleased]` 供后续开发

## 6. 符号资产、Issue 与安全边界

### 6.1 符号白名单资产

`assets/symbols/*.symbols` 是 `resolve_declare` 系统库符号白名单的唯一事实源，构建期由 `build.rs` 校验并压缩嵌入。

- **严禁手工编辑 `*.symbols`**；日常只执行离线校验 `cargo xtask symbols check`（格式硬约束：纯 ASCII、字典序严格递增、无重复、无空行、统一 LF、末尾单换行，由 `build.rs` 与 xtask 双重校验）。
- 刷新符号表使用 `cargo xtask symbols fetch` 并指向干净的发行版 rootfs / SDK，严禁直接扫描宿主开发机系统目录（避免混入第三方库符号）。
- 修改 `deny-exact.txt` 或 `deny-prefixes.txt` 须在 PR 说明符号来源（这些符号由链接单元、CRT 启动代码或动态加载器提供，运行期无法通过外部库动态解析）。
- `.github/workflows/symbols.yml` 每月自动执行上游抓取并提交更新 PR；push 触发时仅当 commit message 含 `[update-symbols]` 才执行抓取。宿主工程试跑示例：`RUSTFLAGS="-Z llvm-plugins=/path/to/libalbedollvm.so -C passes=rl,rp,so,rd,bbs,ad" OLLVM_CONFIG=/path/to/ollvm.toml cargo +nightly build --release`。

### 6.2 Issue 报告所需信息

提交 Bug Issue 时务必附带：

- 启用的 Cargo 特性（`llvm21` / `llvm22` / `llvm23`，或独立进程 / 下游项目使用的 `llvm*-link`）及对应 LLVM 版本；
- `rustc -vV`（含宿主 LLVM 主版本）与 `opt-<major> --version`、操作系统 / CPU 架构 / 目标三元组；
- 目标 Pass 名（含短名）及完整的 `-C passes=` 参数；
- 最小复现样本（精简 `.ll` 或最小 Cargo 工程）与脱敏后的 `ollvm.toml`（含 `OLLVM_CONFIG` 实际加载路径）；
- 预期与实际差异，以及设置 `OLLVM_LOG_LEVEL=DEBUG` 捕获的完整插件日志。

### 6.3 许可证与安全边界

- 本项目采用 [Mozilla Public License 2.0](LICENSE)；提交贡献即表示同意代码在 MPL-2.0 协议下发布（inbound = outbound），无需签署 CLA 或 DCO。
- 测试夹具与示例配置**只能使用假密钥与虚拟路径**（如 `sk-live-0123456789abcdef`），严禁提交真实凭据、本机绝对路径或未公开的私有符号列表。
- 如发现严重安全隐患或崩溃利用链，请勿在公开 Issue 中贴出可利用细节，优先通过仓库 **Security → Advisories** 私密报告，或先开简短 Issue 请求私下联系方式。
- Albedollvm 仅用于合法的软件知识产权保护、LLVM 编译优化与代码混淆技术研究及授权安全评估；严禁用于恶意软件免杀或任何未经授权的攻击活动。
