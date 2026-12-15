# 贡献指南

本文件说明 Albedollvm 的开发流程与工程约定：**环境搭建与分级验证、项目结构与新增 Pass 落点、测试规范、配置规范、开发节奏、代码与提交规范**。

- Pass 行为与配置字段细节：[README.md](README.md)
- 变更记录与破坏性标注：[CHANGELOG.md](CHANGELOG.md)
- 符号白名单资产：[assets/symbols/README.md](assets/symbols/README.md)

项目处于 `0.x` 实验阶段：次版本即可包含破坏性改动，但必须在 CHANGELOG 中标注 **BREAKING**。许可证为 MPL-2.0。

---

## 目录

- [1. 快速开始：环境与本地验证](#1-快速开始环境与本地验证)
- [2. 项目结构与新增 Pass 落点](#2-项目结构与新增-pass-落点)
- [3. 测试约定](#3-测试约定)
- [4. 配置项规范](#4-配置项规范)
- [5. 开发节奏：能实现 → 稳定 → 扩展](#5-开发节奏能实现--稳定--扩展)
- [6. 代码规范](#6-代码规范)
- [7. 符号白名单资产](#7-符号白名单资产)
- [8. 提交与 PR 规范](#8-提交与-pr-规范)
- [9. 文档同步义务](#9-文档同步义务)
- [10. Issue 报告所需信息](#10-issue-报告所需信息)
- [11. 许可证与安全边界](#11-许可证与安全边界)
- [附录 A：新增 Pass 检查单](#附录-a新增-pass-检查单)
- [附录 B：常用命令速查](#附录-b常用命令速查)

---

## 1. 快速开始：环境与本地验证

### 1.1 LLVM 特性、环境变量与工具链

LLVM 主版本通过**互斥**的 Cargo 特性选择，默认启用 `llvm23`：

| Cargo 特性 | LLVM | 前缀环境变量 | CI 钉版测试工具链 | 备注 |
|---|---|---|---|---|
| `llvm21` | 21 | `LLVM_SYS_211_PREFIX` | `1.92.0`（= MSRV） | Windows 使用 `llvm21-link` |
| `llvm22` | 22 | `LLVM_SYS_221_PREFIX` | `nightly-2026-04-02` | |
| `llvm23`（默认） | 23 | `LLVM_SYS_231_PREFIX` | `nightly-2026-12-05` | macOS 全量测试使用此版本 |

```bash
# 默认 LLVM 23 构建
cargo build --release

# 切换到 LLVM 21
cargo build --release --no-default-features --features llvm21

# 非标准安装路径：llvm-config 与 llvm-sys 前缀均需指定
LLVM_CONFIG_PATH=/opt/llvm-22/bin/llvm-config \
LLVM_SYS_221_PREFIX=/opt/llvm-22 \
  cargo build --release --no-default-features --features llvm22
```

**必须且只能启用一个 `llvm*` 特性**；同时启用多个或未启用任何特性都会在编译期报错。

### 1.2 三方版本一致性

插件、宿主 `rustc`、`opt-<major>` 三者的 LLVM 主版本必须严格一致：

- 当前插件绑定版本由 `llvm_pass::LLVM_VERSION_MAJOR` 暴露；
- 测试 harness 按该主版本选择 `opt-<major>` 与匹配的 Rust 工具链；
- 环境变量 `OLLVM_TEST_TOOLCHAIN` 具有最高优先级，并会校验 LLVM 主版本（未安装或版本不匹配分别给出明确错误）；
- 未指定 `OLLVM_TEST_TOOLCHAIN` 时，harness 通过 `rustup toolchain list` 枚举本机工具链，按 `tests/common/toolchain.rs` 的规则表排序，再调用 `rustc -vV` 实测裁决。

### 1.3 `rust-src` 与 `rs2ir` 依赖

- `rs2ir`（Pass 期将内置 Rust 源码编译为 LLVM IR）用于 `stub_mem_builtins` 与 `basic_block_split` 的不透明谓词桩，**要求匹配工具链已安装 `rust-src` 组件**；
- 全部 Cargo 端到端测试（e2e / stress / 零导入）均依赖 `-Z build-std=std,panic_abort,core,alloc`，同样需要 `rust-src`；
- 纯 IR 测试不依赖匹配工具链与 `rust-src`；
- 缺少 `rust-src` 时，e2e 测试会在构建插件前提前失败并提示执行 `rustup component add rust-src`。

### 1.4 平台差异与替代方案

| 平台 | 可执行验证 | 限制与建议 |
|---|---|---|
| Linux | 全量：check / clippy / IR 测试 / Cargo e2e / 压测 / 零导入 | — |
| macOS | 全量（CI：check 用 LLVM 21，全量测试用 LLVM 23） | `build.rs` 会为插件写入 LLVM rpath；**不要**设置全局 `DYLD_LIBRARY_PATH`，否则会干扰 stable `rustc` 加载错误的 `libLLVM.dylib` |
| Windows | check / clippy / `cargo test --lib`（含 `rs2ir` 单测） | 插件以 `llvm21-link` 静态链接独立 LLVM 副本，与宿主 `rustc` / `opt` 的 LLVM 形成双实例，加载型测试（`opt` IR 与 Cargo e2e）会导致堆损坏，**当前不可行**；Windows 开发者建议通过 **WSL2**（搭配 Linux 发行版 LLVM 工具链）运行完整测试套件 |

### 1.5 本地分级验证

本地验证与 CI 逐项对应。改动越靠近 Pass 本体或共享 `ir_utils`，需要执行的验证层级越高：

| 层级 | 命令 | 依赖环境 | 对应 CI job |
|---|---|---|---|
| L0 格式 | `cargo fmt --all -- --check` | stable + rustfmt | `fmt` |
| L0 资产 | `cargo xtask symbols check` | stable | `symbols` |
| L0 xtask | `cargo test -p xtask --locked`<br>`cargo clippy -p xtask --all-targets --locked -- -D warnings` | stable | `symbols` |
| L1 编译 | `cargo check --all-targets --no-default-features --features llvm<XX> --locked` | LLVM `<XX>` | `check` / `msrv` |
| L1 静态 | `cargo clippy --all-targets --no-default-features --features llvm<XX> -- -D warnings` | LLVM `<XX>` | `check` |
| L1 文档 | `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --no-default-features --features llvm23 --locked` | LLVM 23 | `docs` |
| L2 单测 | `cargo test --test <pass>_<layer>_<scenario>` | 按用例层决定 | — |
| L3 全量 | `OLLVM_TEST_TOOLCHAIN=<钉版> cargo test --no-default-features --features llvm<XX> --locked` | 匹配工具链 + `rust-src` | `test` |

补充说明：

- `msrv` job 使用 `1.92.0` + `llvm23` 执行 `cargo check`；`docs` job 固定使用 `llvm23`；
- CI 在 push / PR 到 `main` 时执行：`fmt`、`symbols`、LLVM 21~23 矩阵的 `check` + `clippy`、完整测试矩阵、`msrv`、`docs`；
- **CI 定向测试**：PR 最新提交或非 `main` 分支 push 的提交信息包含 `[TEST_PASSES pass1,pass2]` 时，`test` 矩阵的 `cargo test` 只运行对应 Pass 下的集成测试 target；无标记、push 到 `main`、`workflow_dispatch` 均执行全量测试。Pass 名使用 `tests/passes/<pass>/` 目录名，也支持短名 `rl` / `rp` / `so` / `rd` / `bbs`。定向模式不运行 `--lib`、`tests/toolchain_rules.rs` 与 Windows `--lib` 步骤，其他 CI job 不受影响。可本地预览：
  ```bash
  cargo xtask ci-test-plan --message "[TEST_PASSES basic_block_split]"
  ```
- Windows 上 `cargo test` 仅执行 `--lib`（见 [1.4](#14-平台差异与替代方案)）；
- e2e 产物目录：插件位于 `target/test-plugin-llvm<major>/release/`，被测工程位于 `target/test-<package>-llvm<major>-<suite_tag>`；插件源码更新后，harness 会依据 mtime 戳记自动重建。

---

## 2. 项目结构与新增 Pass 落点

### 2.1 仓库结构总览

```text
├── assets/
│   ├── banner.svg
│   └── symbols/                      # resolve_declare 白名单唯一事实源
│       ├── elf.symbols / macho.symbols / coff.symbols   # 禁止手改
│       ├── deny-exact.txt / deny-prefixes.txt
│       └── README.md
├── src/
│   ├── lib.rs                        # export_llvm_plugin!；注册长名 + 短名
│   ├── passes/                       # Pass 实现：一 Pass 一文件
│   │   ├── mod.rs
│   │   ├── basic_block_split.rs  remove_leak.rs  resolve_declare.rs
│   │   └── rust_remove_panic.rs   slice_obfuscation.rs
│   └── utils/
│       ├── conf.rs                   # OllvmConfig 装配 + CONFIG 单例 + finalize 链
│       ├── conf/                     # 配置模型：与 passes/ 一一对应
│       │   ├── basic_block_split.rs  remove_leak.rs  resolve_declare.rs
│       │   ├── rust_remove_panic.rs  slice_obfuscation.rs
│       │   ├── target_func.rs        # 跨 Pass 选函数 / 选符号规则引擎
│       │   ├── rust_toolchain.rs     # rs2ir 使用的工具链配置
│       │   └── default_rules/        # 内置保留表 + 白名单懒解压查询
│       ├── ir_utils/                 # link.rs / rewrite/ / rs2ir/（Pass 共享基础设施）
│       ├── logger.rs                 # OLLVM_LOG_LEVEL / OLLVM_LOG_COLOR
│       └── mod.rs
├── tests/
│   ├── common/mod.rs                 # 测试 harness（见 3.2）
│   ├── common/toolchain.rs           # LLVM ↔ Rust 规则表 + 工具链自动探测
│   ├── samples/poj_cargo/            # 公共压测样例（gate profile，独立于所有 Pass）
│   ├── toolchain_rules.rs            # 规则表 / rustup 解析的纯逻辑测试
│   └── passes/                       # 测试根目录：一 Pass 一目录
│       ├── basic_block_split/  remove_leak/  resolve_declare/
│       ├── rust_remove_panic/   slice_obfuscation/
├── xtask/                            # cargo xtask 工程校验与符号抓取工具
├── build.rs                          # 压缩 assets/symbols/*.symbols → OUT_DIR
├── Cargo.toml                        # 含全部 [[test]] 注册
├── ollvm.toml                        # 示例配置（新增配置段必须同步）
├── CHANGELOG.md / README.md / LICENSE
```

命名一致性原则：**配置段名 = Pass 测试目录名 = 源文件名**（统一使用 `snake_case`）。

### 2.2 新增 Pass 的四个强制落点

新增一个 Pass（以 `snake_case` 名称 `<pass>` 为例）必须同时完成以下四个代码落点与同步项，缺一不可：

| # | 位置 | 必须动作 |
|---|---|---|
| 1 | `src/passes/<pass>.rs` + `src/passes/mod.rs` | 实现 `ModulePass`；定义 `pub const PASS_NAME: &str` 并由 `name()` 返回；在 `mod.rs` 声明模块 |
| 2 | `src/utils/conf/<pass>.rs` + `src/utils/conf.rs` | 定义配置结构体（`#[serde(default)]`）并手写 `Default`；将字段挂载到 `OllvmConfig`；若有参数校验则实现 `finalize()` 并**在 `OllvmConfig::load()` 链中登记** |
| 3 | `tests/passes/<pass>/` | 建立独立测试目录，目录结构与必备文件见 [2.3](#23-testspassespass-目录规范) |
| 4 | `Cargo.toml` | 为该 Pass 下的每个测试文件显式注册 `[[test]]`，规范见 [2.4](#24-cargotoml-test-注册规范) |

同步项（缺少任一项即视为未完成）：

- `src/lib.rs` 的 `register_module_pipeline_parsing_callback` 注册**长名与短名**两路；
- `ollvm.toml` 增加对应示例配置段；
- `README.md` 的 Pass 一览表与仓库结构树同步更新；
- `CHANGELOG.md` 的 `[Unreleased] → Added` 记录新增 Pass。

`PASS_NAME` 与 `target_func` 规则中的 `pass` / `passes` 字段为**逐字符精确匹配**（见 `src/utils/conf/target_func.rs`）。新 Pass 建议统一将 `PASS_NAME` 设为与配置段名一致的 `snake_case`；若需对接既有规则，请参考当前各 Pass 的实际定义：

| Pass | `PASS_NAME` 常量值 | 是否接入 `target_func` |
|---|---|---|
| `RemoveLeak` | `RemoveLeak` | 否 |
| `RustRemovePanic` | （暂未定义 `PASS_NAME`） | 否 |
| `SliceObfuscation` | `SliceObfuscation` | 否（使用自有 `[[slice_obfuscation.rules]]`） |
| `ResolveDeclare` | `resolve_declare` | 是 |
| `BasicBlockSplit` | `BasicBlockSplit` | 是 |

### 2.3 `tests/passes/<pass>/` 目录规范

```text
tests/passes/<pass>/
├── demo_cargo/                 # 最小 Cargo 工程：验证 Pass 效果 + 运行期自检
│   ├── Cargo.toml              # name = "atest"；必须含空 [workspace] 表
│   ├── Cargo.lock              # 必须提交
│   └── src/main.rs
├── demo_llvm_ir/               # 最小 LLVM IR 样本（可多个，按场景拆文件）
│   └── <sample>.ll
├── test_ir_disabled.rs         # 必选：配置关闭时 Pass 跳过、IR 保持不变
├── test_ir_<scenario>.rs       # 按变换形态拆分的 IR 级测试
├── test_cargo_e2e.rs           # 必选：demo_cargo 编译 + 运行期自检通过
├── test_cargo_stress.rs        # 必选：挂载 poj_cargo，gate profile 全部检查项通过
└── support.rs                  # 可选：仅当多个用例需共享构建配置时使用（如 resolve_declare）
```

硬性规则：

1. **单个 `.rs` 测试文件只允许包含一个 `#[test] fn run()`**；多场景必须拆分为独立文件。
2. 文件名固定为 `test_<layer>_<scenario>.rs`，对应 Cargo 目标名为 `<pass>_<layer>_<scenario>`。`layer` 以 `ir` / `cargo` 为主，可按专项目标扩展（例如 `no_import` 用于零导入用例）。
3. 每个测试文件开头固定引入 harness：
   ```rust
   #[path = "../../common/mod.rs"]
   mod common;
   ```
   （顶层 `tests/toolchain_rules.rs` 使用 `#[path = "common/mod.rs"]`。）
4. 场景配置 TOML **就近内联**为 `r#"..."#`；需要探测工具链时填写 `toolchain = "__TEST_TOOLCHAIN__"` 占位符。harness 仅在检测到该占位符时才探测本机工具链，确保纯 IR 测试在无匹配工具链的机器上仍可独立运行。
5. IR 级测试统一调用 `common::run_opt("<pass>", "<sample>.ll", "<短名>,verify", toml)`。
6. 平台专属用例使用文件级门控，例如 `#![cfg(target_os = "linux")]`。
7. 构建、运行与符号解析等公共能力统一调用 `tests/common/mod.rs`，禁止在单个测试文件内重复实现。
8. `demo_cargo` 仅编写验证该 Pass 效果所需的最小代码；通用语言特性与运行时语义回归统一交给 `tests/samples/poj_cargo`。

### 2.4 `Cargo.toml` `[[test]]` 注册规范

每个测试文件都必须在 `Cargo.toml` 中显式注册，按 Pass 分组并保留分隔注释：

```toml
# ---- slice_obfuscation ----

[[test]]
name = "slice_obfuscation_cargo_e2e"
path = "tests/passes/slice_obfuscation/test_cargo_e2e.rs"
```

- `name` = `<pass>_<layer>_<scenario>`，全局唯一；
- `path` = `tests/passes/<pass>/test_<layer>_<scenario>.rs`；
- **防呆说明**：漏写 `[[test]]` 不会触发编译错误，但会导致 CI 静默跳过该测试。新增测试后务必运行 `cargo test --test <name>` 确认目标可被发现；`cargo xtask ci-test-plan` 也会校验选中 Pass 的 `tests/passes/<pass>/test_*.rs` 与 `Cargo.toml` 注册一致性；
- 依赖变更必须同步更新 `Cargo.lock`（CI 全程使用 `--locked`）。

---

## 3. 测试约定

### 3.1 三层测试架构

| 测试层 | 存放位置 | 核心职责 | 触发时机 |
|---|---|---|---|
| IR 级 | `demo_llvm_ir/` + `test_ir_*.rs` | 验证 IR 变换形态、跳过条件、配置开关 | 每次改动 IR 生成或改写逻辑 |
| Cargo 效果 | `demo_cargo/` + `test_cargo_e2e.rs` | 验证编译期与运行期可见效果（字符串擦除/解密、panic 终止、导入表收敛等） | 每次改动用户可见功能 |
| 语义压测 | `tests/samples/poj_cargo` + `test_cargo_stress.rs` | 验证**不破坏程序语义**：控制流与 PHI、并发与 TLS、原子操作、FFI 与 C++ 桥接、内联汇编、SIMD、unwind、正则与压缩、本地 HTTP 服务 | 每次改动 Pass 本体或共享 `ir_utils` |

压测约束：

- `poj_cargo` 使用 `gate` profile：`opt-level = 3` + fat LTO + 单 CGU + `panic = "unwind"`；
- 默认开启 `panic-probes` feature（包含依赖 `catch_unwind` 的探测项）；会剥离 panic 机制的 Pass（如 `rust_remove_panic`）在调用压测时必须通过 `--no-default-features` 关闭该特性；

### 3.2 harness 公共 API

测试代码只能通过 `tests/common/mod.rs` 调用公共能力：

- **路径解析**：`manifest_dir` / `pass_dir` / `demo_llvm_ir` / `cargo_demo` / `cargo_demo_nostartfiles` / `stress_sample`
- **基准常量**：`STRESS_SAMPLE_PACKAGE` / `STRESS_SAMPLE_PROFILE` / `STRESS_SAMPLE_TIMEOUT` / `TEST_TOOLCHAIN_PLACEHOLDER` / `default_target`
- **构建调度**：`get_plugin_dylib` / `run_opt` / `build_demo_atest` / `build_demo_atest_with`（`CargoBuildOptions`）/ `build_stress_sample`（`StressOptions`）/ `build_cargo_project`
- **运行与二进制断言**：`run_capturing` / `run_demo` / `run_stress_sample` / `undefined_dynamic_symbols`（原生解析 ELF64 与 PE，Mach-O 走 `nm` 兜底）
- **工具链探测**：`test_toolchain` / `test_toolchain_for_build_std`

e2e 构建由 harness 统一接管：自动注入匹配工具链、`-Z build-std=std,panic_abort,core,alloc`、`RUSTC_BOOTSTRAP=1`、清除 `RUSTC_WRAPPER`、传递 `-Z llvm-plugins=... -C passes=...`，并按 `suite_tag` 隔离构建缓存目录。**同一配置组合必须保持固定的 `suite_tag`**，避免缓存失效导致重复编译标准库。

### 3.3 日志断言契约

IR 测试会直接断言插件输出的日志子串与统计计数，例如：

- `Pass 已在配置中禁用，跳过。`
- `发现 10 个外部声明` / `原地跳板 4 个` / `白名单闸门拦截 4 个符号`
- `常量数组混淆完成：成功替换 6 处指令引用……`

约定如下：

- **Pass 的关键日志文案与统计口径属于测试契约**，修改文案或计数逻辑必须同步更新对应断言；
- 新增 Pass 至少输出两类可断言日志：配置禁用时的跳过日志、变换完成时的统计摘要日志；
- 断言统一使用 `logs.contains(...)`，避免依赖整行精确匹配（防止日志前缀或 ANSI 颜色码变动引起脆弱失败）。

### 3.4 平台门控与已知不可测范围

- 平台专属用例使用文件级 `#![cfg(target_os = "linux")]` 等条件编译门控；
- Windows 平台加载型测试受限于 LLVM 双实例问题（见 [1.4](#14-平台差异与替代方案)），不得为了“强行通过 CI”而削弱断言或静默跳过核心检查；
- 主动跳过的复杂 IR 形态必须在代码注释与文档中明确记录原因（参考 `basic_block_split` 的 `should_skip_function`：仅声明函数、EH personality、`token` 型指令、`musttail` 调用、异常处理/间接跳转终结指令、基本块数量超限）。

---

## 4. 配置项规范

1. 配置结构体统一使用 `#[derive(Debug, Clone, Deserialize)] #[serde(default)]`，所有默认值写在手写 `impl Default` 中，不依赖 serde 字段级缺省函数。
2. 参数校验与归一统一放在 `finalize(&mut self)`：**输出 `pwarn!` 并就地修正**（截断或回退默认值），禁止在 `finalize()` 中 panic；当 `enabled == false` 时应提前返回。
3. 凡实现 `finalize()` 的配置模块，必须在 `OllvmConfig::load()` 的初始化链中显式调用（当前已登记：`remove_leak`、`target_func`、`rust_toolchain`、`slice_obfuscation`、`resolve_declare`、`basic_block_split`；`rust_remove_panic` 无校验逻辑）。
4. 接入 `target_func` 规则引擎时：
   - 定义 `PASS_NAME`，配置规则中的 `pass` / `passes` 必须与之逐字符一致（TOML 键名 `passes`，别名 `pass`，支持单字符串或字符串数组）；
   - `passes` 为空表示跨 Pass 全局通配；`exclude = true` 的排除规则优先级高于启用规则；
   - 未命中任何规则时返回 `Abstain`，交由 Pass 自身的 `prob_pct` / `other_pct` 概率参数决定；
   - `scope` 支持 `any`（默认）/ `import` / `definition`；`level` 有效范围为 `0..=3`，越界值在 `finalize()` 中截断。
5. 概率类字段统一使用 `u8` 百分比并在 `finalize()` 中截断至 `100`；预算类字段需明确上限与作用域语义（单函数 / 单基本块 / 单控制流边）。
6. 删除或重命名配置字段属于破坏性变更，`0.x` 阶段不保留废弃兼容层，但必须在 `CHANGELOG.md` 中显式标注 **BREAKING**。
7. **临时调试用环境变量开关不得作为正式配置接口**；任何调试开关在合并前或进入扩展阶段前必须清理，或收敛为 `ollvm.toml` 中的正式配置项。

---

## 5. 开发节奏：能实现 → 稳定 → 扩展

功能开发按三个递进阶段推进。**推荐一阶段一 PR**，避免将高风险边界扩展混入初始实现中。

### 阶段 1 · 能实现（核心效果跑通）

目标：在最小输入样本上稳定产生预期的 IR 变换与二进制运行效果。

- **开发顺序**：先编写 `demo_llvm_ir/<sample>.ll` 与 `demo_cargo/` 锚定预期输入输出，再实现 Pass 本体；
- **必备交付**：完成 [2.2](#22-新增-pass-的四个强制落点) 的全部代码落点与文档同步；交付 `test_ir_disabled.rs` + 至少一个 `test_ir_<scenario>.rs` + `test_cargo_e2e.rs`；
- **配置收敛**：仅暴露跑通核心路径所需的最小字段，`finalize()` 完成基本边界校验；
- **变更记录**：CHANGELOG 仅客观描述已实现的变换效果，不承诺对抗强度或全语法覆盖。

**验收线**：`cargo test --test <新增目标>` 全绿；`fmt` 与 `clippy -D warnings` 零警告。

### 阶段 2 · 稳定（边界形态与语义压测）

目标：在复杂真实负载与极端 IR 形态下不破坏程序语义、不触发 LLVM 断言崩溃、不生成非法 IR。

- **必备交付**：交付 `test_cargo_stress.rs`（`poj_cargo` 在 `gate` profile 下全部检查项通过）；
- **边界覆盖**：结合 Pass 触及的 IR 层面补充极端场景用例，包括：空函数 / 仅声明函数、复杂 PHI 节点、`ConstantExpr` 常量表达式、跨函数共享常量、Comdat 段、WinEH funclet、变参函数、超大基本块/函数、异常展开路径（`invoke`/`landingpad`）、`musttail` 调用等；
- **跨版本交叉验证**：至少在当前开发 LLVM 版本与另一主版本上各跑通一次全量 `cargo test`；LLVM 21~23 三特性下 `check` / `clippy` 零警告；`cargo doc -D warnings` 通过；
- **边界显式化**：在代码注释与文档中列明主动跳过的形态及原因；
- **缺陷回归闭环**：每个修复的 Bug 必须配套一条最小回归测试（例如 ThinLTO 崩溃、`ConstantExpr` 被常量折叠、解析桩返回栈残留值、解析桩自递归等，均由最小失败用例固化回归）。

**验收线**：IR + e2e + stress 在 CI 全矩阵通过；无新增无理由 `#[allow]`；无遗留临时调试开关。

### 阶段 3 · 扩展（强度、覆盖面与平台延伸）

目标：在稳定基线上按单一维度渐进增强能力，确保每次扩展可独立评估与回滚。

- **单维度迭代**：每轮仅扩展一个正交维度（例如：`level` 等级梯度、`other_pct` 抽样策略、预算上限控制、新目标平台/符号覆盖、新 LLVM 主版本适配）；
- **同步更新**：扩展配置项时同步更新默认值、`finalize()` 校验、`ollvm.toml`、`README.md` 与 `CHANGELOG.md`（破坏性变动标 **BREAKING**）；
- **符号与版本扩展**：扩展符号白名单需写明上游数据源并确保 `cargo xtask symbols check` 通过（**严禁手改 `*.symbols`**）；扩展 LLVM 主版本需同步 Cargo 特性、`LLVM_SYS_*_PREFIX`、CI 矩阵与 `tests/common/toolchain.rs` 规则表；
- **全量回归**：每轮扩展完成后必须完整重跑阶段 2 的全部压测与边界用例，严禁降低既有测试强度或删除断言。

### 阶段与 PR 粒度对照

| 阶段 | 建议 Commit / PR 标题 | 合并验收底线 |
|---|---|---|
| 能实现 | `feat: add <Pass> pass with <核心效果>` | `disabled` + IR 场景 + `cargo e2e` 通过，四个落点与同步项齐全 |
| 稳定 | `fix:` / `test:` 系列小粒度 PR | 三版 LLVM 下压测全绿，边界用例成组覆盖，每个 Bug 有回归用例 |
| 扩展 | `feat(<pass>): <具体扩展点>` | 阶段 2 全量回归通过 + `ollvm.toml` / `README.md` / `CHANGELOG.md` 同步 |

---

## 6. 代码规范

### 6.1 文件头

所有 `.rs` 源文件顶部必须包含 MPL-2.0 SPDX 许可证头，空一行后标注仓库相对路径：

```rust
// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at [https://mozilla.org/MPL/2.0/](https://mozilla.org/MPL/2.0/).

// src/passes/<pass>.rs
```

> `tests/samples/poj_cargo` 作为模拟用户工程的压测夹具，允许在同一位置用一行中文描述替代路径注释。

### 6.2 格式化与静态检查

- 提交前执行 `cargo fmt --all`（仓库采用 `rustfmt` 默认风格，**不要**在功能 PR 中新增或修改 `rustfmt.toml`）；
- `cargo clippy --all-targets -- -D warnings` 必须零警告通过；
- `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` 必须零警告通过；
- 禁止随意添加 `#[allow(...)]` 压制警告（`src/lib.rs` 顶层已有 `#![allow(unused)]`，子模块内勿重复堆叠）。

### 6.3 `unsafe` 与 LLVM C API 边界

由于深度绑定 LLVM C API，工程内存在较多 `unsafe` 调用。新增 `unsafe` 代码必须遵守：

- **安全封装优先**：优先使用 `inkwell` 提供的安全封装；仅当 `inkwell` 未暴露所需能力时再调用裸 `llvm-sys` 接口；
- **强制不变量注释**：每个 `unsafe` 块前必须用中文注释写明安全前提（例如：LLVM 对象所属上下文与生命周期、指针非空与类型匹配、不会破坏 `LLVMContext` 常量池或唯一化表）；
- **高危操作对齐**：涉及 `LLVMContext` 常量池修改、`GlobalValue` 替换、PHI 节点重构或 `ConstantExpr` 展开时，务必参照 `src/passes/resolve_declare.rs` 与 `src/utils/ir_utils/rewrite/` 的既有实现与安全注释。

### 6.4 Pass 实现与 IR 改写契约

编写或修改 Pass 本体时，需遵守以下 IR 工程约定：

- **`PreservedAnalyses` 契约**：凡修改了函数控制流图（CFG）、指令序列或全局符号定义的 Pass，必须准确返回 `PreservedAnalyses::none()`（或仅声明确实未受影响的分析集），防止下游 LLVM Pass 复用过期的 `DominatorTree`、`LoopInfo` 或 `MemorySSA` 引发崩溃；
- **`ir_utils` 复用边界**：跨模块链接与符号绑定统一走 `src/utils/ir_utils/link.rs`，指令/常量/PHI 改写统一走 `src/utils/ir_utils/rewrite/`，运行期桩编译统一走 `src/utils/ir_utils/rs2ir/`。避免在单个 Pass 内重复实现底层 IR 改写逻辑，以免遗漏 `ConstantExpr` 或共享全局常量边界；
- **确定性输出要求**：严禁直接依赖 `HashMap` / `HashSet` 的随机迭代顺序生成基本块、指令序列或新符号名称；涉及影响 IR 布局的集合遍历时，统一使用有序容器（如 `BTreeMap` / `Vec`）或确定性排序，确保相同输入与配置下生成的 IR 完全一致、可稳定 diff。

### 6.5 日志与注释风格

- 日志统一使用 `pdebug!` / `pinfo!` / `pwarn!` 宏，并携带规范的 `TAG` / `PASS_NAME` 标签；
- 关键日志文案属于测试契约，调整前需同步检查断言（见 [3.3](#33-日志断言契约)）；
- 代码注释与文档使用简体中文编写，标识符、CLI 命令、配置键名与日志关键字保持英文原样。

#### 注释精简原则（`//` / `//!` / `///`）

所有注释遵循**精简且关键**：只保留读代码无法自行获得的信息，避免长段冗余注释。

**必须保留**

- 不变量与安全前提：尤其是 `unsafe` 块的对象生命周期、指针有效性、不会破坏 `LLVMContext` 常量池或唯一化表等（见 [6.3](#63-unsafe-与-llvm-c-api-边界)）；
- 外部约束：LLVM / 目标平台 / 上游库的特殊行为，以及「为什么不能换一种写法」；
- 会复发的坑：触发条件 + 后果，一到两行写清；
- 非显然的取舍：选择当前方案而非更直观方案的原因。

**必须删除**

- 复述代码已表达的内容（"是什么"），以及能由命名、类型、函数签名说明的信息；
- 过程性叙述（"先…然后…最后…"）与逐行对应的实现说明；
- 已被代码取代的历史方案，以及可从 `git log` / `CHANGELOG.md` 查到的变更记录；
- 注释掉的旧代码；没有触发条件与处理计划的 `TODO` / `FIXME`。

**篇幅约束**

- 单条注释以「一眼读完」为限：行注释建议不超过 3~5 行；模块与文档注释只写职责、契约与指针；
- 背景推导、设计演进、实验数据等长内容放 `README.md` 或对应设计文档，源码中只留一行指针；
- 确需较长说明时拆成短条目列表，禁止整段散文式注释。

**三种注释的分工**

| 形式 | 用途 | 禁止 |
|---|---|---|
| `//` | 当前语句 / 块的不变量、风险与原因 | 复述语句含义、记录调试过程 |
| `//!` | 模块职责 + 关键约束 + 相关模块 / 配置段指针 | 实现细节、演进历史、长篇背景 |
| `///` | 公开契约：参数与返回值语义、panic / 错误行为、`unsafe fn` 安全前提、使用限制 | 实现步骤、内部变量说明 |

**示例**

```rust
// 反例：复述实现 + 过程叙述
// 遍历所有基本块，找到第一个不含 PHI 的位置，插入解析调用，
// 然后把原操作数替换成返回值，最后删除旧声明。

// 正例：只保留不变量与原因
// 插入点必须落在首个非 PHI 指令之前（即所有 PHI 之后）：
// LLVM 要求 PHI 位于块首，插到 PHI 之前会生成非法 IR。
```

> **存量说明**：仓库已有少量较长注释块（如 `src/utils/conf/resolve_declare.rs`、`src/passes/resolve_declare.rs`、`src/utils/ir_utils/rewrite/mod.rs`）。**不要求为统一风格回改历史注释**，但新增或修改的注释必须遵循本原则；触碰这些文件时顺手精简所改段落。

---

## 7. 符号白名单资产

`assets/symbols/*.symbols` 是 `resolve_declare` 系统库符号白名单的**唯一事实源**，在 `build.rs` 构建期经 LZ4 压缩后通过 `include_bytes!` 嵌入插件二进制。

- **严禁手工编辑 `*.symbols` 文件**；日常开发只需执行离线格式校验：
  ```bash
  cargo xtask symbols check
  ```
- 确需刷新符号表时，使用 `cargo xtask symbols fetch` 并指向**干净的系统发行版 rootfs / SDK**，严禁直接扫描宿主开发机系统目录（避免混入第三方库符号）；
- **格式硬约束**（由 `build.rs` 与 `xtask` 双重校验）：纯 ASCII 字符、字典序严格递增、无重复行、无空行、统一 LF 换行、文件末尾保留单个换行符（`.gitattributes` 已锁定 LF）；
- 修改 `deny-exact.txt` 或 `deny-prefixes.txt` 必须在 PR 中说明具体符号来源（此类符号由链接单元、CRT 启动代码或动态加载器本身提供，运行期不可能通过外部库动态解析）；
- CI 每月自动执行一次上游符号抓取并提交更新 PR（`.github/workflows/symbols.yml`）；push 触发时仅当 commit message 包含 `[update-symbols]` 标记才会执行抓取任务。

---

## 8. 提交与 PR 规范

### 8.1 Commit Message

采用英文 Conventional Commits 规范，保持提交历史线性整洁：

```text
feat: add BasicBlockSplit pass with opaque-predicate guarded edges
fix: type resolver loop fallback as pointer
test: keep posix memcmp sign check from being folded
ci: limit windows tests to lib unit tests
build: tolerate CRLF symbol assets on windows
chore(symbols): update resolve_declare whitelist
feat(conf)!: rename slice_obfuscation legacy threshold field
```

- **单一主题原则**：一 PR 只解决一个明确问题，不要将全局格式化、CI 调整与功能开发混杂在同一提交中；
- 破坏性配置或接口变更建议在 type/scope 后添加 `!`（或附带 `BREAKING CHANGE:` footer），并与 `CHANGELOG.md` 保持一致。

### 8.2 PR 描述要素

提交 PR 时请在描述中清晰说明：

1. **改动动机与影响范围**：涉及哪些 Pass、配置段、共享 `ir_utils` 或符号资产；
2. **本地验证层级**：实际执行的验证命令与对应的 LLVM 版本（见 [1.5](#15-本地分级验证)）；
3. **测试三层覆盖情况**：IR 级 / Cargo e2e / 压测是否均已覆盖，若有未覆盖层需说明原因；
4. **文档与配置同步**：`ollvm.toml`、`README.md`、`CHANGELOG.md` 是否已同步更新；
5. **破坏性变更声明**：是否包含 **BREAKING** 改动及迁移说明。

---

## 9. 文档同步义务

代码变更涉及以下范围时，必须在同一 PR 内完成对应文档与注册项同步（新增 Pass 完整落点见 [2.2](#22-新增-pass-的四个强制落点)）：

| 变更类型 | 必须同步的文件 |
|---|---|
| 新增 / 删除 Pass | `src/lib.rs`、`src/passes/mod.rs`、`src/utils/conf.rs`、`README.md`（Pass 表与结构树）、`ollvm.toml`、`CHANGELOG.md` |
| 新增 / 改名 / 删除配置字段 | `ollvm.toml` 示例、`README.md` 配置章节、`CHANGELOG.md`（破坏性改动标 **BREAKING**） |
| 新增 / 删除测试文件 | `Cargo.toml` 的 `[[test]]` 注册、`README.md` 结构树 |
| 用户可见变换行为调整 | `CHANGELOG.md` `[Unreleased]`（按 `Added` / `Changed` / `Fixed` / `Security` 分类） |
| 符号白名单抓取流程调整 | `assets/symbols/README.md`、`CHANGELOG.md` |

> **CHANGELOG 原则**：所有用户可见的功能增删、配置改动与 Bug 修复必须写入 `[Unreleased]`；纯内部代码整理、CI 脚本或格式化调整可省略。

---

## 10. Issue 报告所需信息

编译器 Pass 问题高度依赖工具链版本与目标平台特征。提交 Bug Issue 时请务必附带以下环境与复现信息：

- **构建特性与 LLVM 版本**：启用的 Cargo 特性（`llvm21` / `llvm22` / `llvm23` / `llvm*-link`）及对应 LLVM 版本；
- **宿主工具链版本**：`rustc -vV` 输出（含宿主 LLVM 主版本）与 `opt-<major> --version`；
- **运行环境**：操作系统、CPU 架构与目标三元组（Target Triple）；
- **Pass 与管线参数**：目标 Pass 名（含短名，如 `resolve_declare` / `rd`）及完整的 `-C passes=` 参数；
- **最小复现样本**：精简后的 `.ll` 文件或最小 Cargo 复现工程；
- **配置快照**：脱敏后的 `ollvm.toml` 内容，以及 `OLLVM_CONFIG` 实际加载的文件路径；
- **预期与实际差异**：期望的 IR / 二进制行为与实际输出的对比；
- **详细诊断日志**：设置 `OLLVM_LOG_LEVEL=DEBUG` 运行后捕获的完整插件日志。

---

## 11. 许可证与安全边界

- **开源协议**：本项目采用 [Mozilla Public License 2.0](LICENSE)。向本仓库提交贡献即表示你同意你的代码在 MPL-2.0 协议下发布（inbound = outbound），无需额外签署 CLA 或 DCO。
- **测试数据脱敏**：所有测试夹具与示例配置**只能使用假密钥与虚拟路径**（例如 `sk-live-0123456789abcdef`），严禁提交任何真实凭据、本机绝对路径或未公开的私有符号列表。
- **漏洞披露渠道**：如发现插件本身的严重安全隐患或崩溃利用链，请勿在公开 Issue 中直接贴出可利用细节；请优先通过仓库 **Security → Advisories（Private Vulnerability Reporting）** 提交加密报告，或先开简短 Issue 请求维护者提供私下联系方式。
- **合法使用边界**：Albedollvm 旨在服务于合法的软件知识产权保护、LLVM 编译优化与代码混淆技术研究及授权安全评估；严禁将本项目用于恶意软件免杀或任何未经授权的攻击活动。

---

## 附录 A：新增 Pass 检查单

> 按阶段勾选；括号内为对应正文小节。阶段定义见 [5](#5-开发节奏能实现--稳定--扩展)。

### A.1 阶段 1 · 能实现

```text
[ ] src/passes/<pass>.rs 实现 ModulePass，定义 PASS_NAME 并由 name() 返回；src/passes/mod.rs 声明模块        (2.2)
[ ] src/utils/conf/<pass>.rs 配置结构体 + 手写 Default；字段挂载到 OllvmConfig                               (2.2 / §4 第 1 条)
[ ] 若有校验：实现 finalize() 并在 OllvmConfig::load() 链中登记；只 pwarn! + 就地修正，禁止 panic           (§4 第 2、3 条)
[ ] src/lib.rs 注册长名与短名两路                                                                            (2.2)
[ ] ollvm.toml 示例段 / README Pass 表与结构树 / CHANGELOG [Unreleased] → Added                             (2.2 / 9)
[ ] tests/passes/<pass>/demo_llvm_ir/<sample>.ll 最小 IR 样本                                                (2.3)
[ ] tests/passes/<pass>/demo_cargo/：name = "atest"，含空 [workspace] 表，Cargo.lock 已提交                  (2.3)
[ ] test_ir_disabled.rs：断言「Pass 已在配置中禁用，跳过。」且输出 IR 不变                                  (2.3 / 3.3)
[ ] 至少一个 test_ir_<scenario>.rs：run_opt 第三参为 "<短名>,verify"                                         (2.3 / 3.2)
[ ] test_cargo_e2e.rs：run_demo 运行期自检通过                                                              (2.3 / 3.2)
[ ] 每个测试文件仅一个 #[test] fn run()，且含 #[path = "../../common/mod.rs"] mod common;                   (2.3)
[ ] Cargo.toml 为每个测试文件注册 [[test]]（name = <pass>_<layer>_<scenario>）                              (2.4)
[ ] cargo test --test <name> 能发现并通过该目标（防漏注册静默跳过）                                         (2.4)
[ ] cargo fmt / clippy -D warnings / doc -D warnings 零警告                                                 (1.5 / 6.2)
[ ] 若接入 target_func：规则 pass = [...] 与 PASS_NAME 逐字符一致                                           (2.2 / §4 第 4 条)
```

### A.2 阶段 2 · 稳定

```text
[ ] test_cargo_stress.rs：poj_cargo 在 gate profile 下全部检查项通过                                        (3.1 / 5)
    （剥离 panic 的 Pass 需 --no-default-features 关闭 panic-probes）
[ ] 边界 IR 场景成组补齐：空函数 / 仅声明、复杂 PHI、ConstantExpr、共享常量、Comdat、WinEH funclet、
    变参函数、超大函数、invoke / landingpad、musttail                                                       (5)
[ ] 主动跳过的形态在代码注释与文档中写明原因                                                              (3.4)
[ ] 每个修复的 Bug 配套最小回归用例                                                                         (5)
[ ] 跨版本交叉验证：当前 LLVM 版本 + 另一主版本各跑一次全量 cargo test；三特性 check / clippy 零警告       (1.5 / 5)
[ ] 平台专属用例使用文件级 #![cfg(...)] 门控；未为通过 CI 削弱断言或静默跳过核心检查                       (3.4)
[ ] 无新增无理由 #[allow]；无遗留临时调试用环境变量开关                                                    (6.2 / §4 第 7 条)
```

### A.3 阶段 3 · 扩展

```text
[ ] 本轮仅扩展一个正交维度（level 等级 / other_pct 抽样 / 预算上限 / 平台与符号覆盖 / LLVM 主版本）       (5)
[ ] 新增或改名配置字段：默认值 + finalize() 校验 + ollvm.toml + README + CHANGELOG（破坏性标 BREAKING）     (4 / 9)
[ ] 符号白名单扩展：写明上游数据源，cargo xtask symbols check 通过，未手改 *.symbols                       (7)
[ ] LLVM 主版本扩展：同步 Cargo 特性、LLVM_SYS_*_PREFIX、CI 矩阵、tests/common/toolchain.rs 规则表          (1.1 / 5)
[ ] 完整重跑阶段 2 的全部压测与边界用例，未降低既有断言强度                                                (5)
```

### A.4 每次提交都应确认

```text
[ ] 新增 / 修改 .rs 文件带 MPL-2.0 SPDX 文件头与仓库相对路径注释行                                        (6.1)
[ ] 新增 unsafe 块前有中文安全前提注释（生命周期 / 指针有效性 / 常量池不被破坏）                            (6.3)
[ ] 修改 CFG、指令序列或全局符号的 Pass 正确返回 PreservedAnalyses                                          (6.4)
[ ] IR 改写复用 src/utils/ir_utils（link / rewrite / rs2ir），未在 Pass 内重复实现底层改写                  (6.4)
[ ] 影响 IR 布局的遍历不依赖 HashMap / HashSet 随机顺序（用 BTreeMap / Vec 或确定性排序）                   (6.4)
[ ] 新增 / 修改的 //、//!、/// 注释精简且关键：无复述代码、无过程叙述、无长段背景                            (6.5)
[ ] 关键日志文案与统计口径同测试断言保持一致                                                               (3.3)
[ ] 测试夹具与示例配置只用假密钥与虚拟路径                                                                 (11)
```

---

## 附录 B：常用命令速查

```bash
# ── 构建插件（LLVM 版本通过互斥特性选择）────────────────────────────────────
cargo build --release                                              # 默认 llvm23
cargo build --release --no-default-features --features llvm21
LLVM_CONFIG_PATH=/opt/llvm-22/bin/llvm-config \
LLVM_SYS_221_PREFIX=/opt/llvm-22 \
  cargo build --release --no-default-features --features llvm22    # 非标准安装路径

# ── L0：不需要匹配工具链 ───────────────────────────────────────────────────
cargo fmt --all -- --check
cargo xtask symbols check                                          # 校验已提交符号资产（离线）
cargo test -p xtask --locked
cargo clippy -p xtask --all-targets --locked -- -D warnings
cargo xtask ci-test-plan --message "[TEST_PASSES bbs]"   # 预览 CI 定向测试目标

# ── L1：编译与静态检查（把 llvm23 换成目标版本）─────────────────────────────
cargo check  --all-targets --no-default-features --features llvm23 --locked
cargo clippy --all-targets --no-default-features --features llvm23 -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --no-default-features --features llvm23 --locked

# ── L2：单个测试目标（目标名 = <pass>_<layer>_<scenario>）──────────────────
cargo test --test slice_obfuscation_cargo_e2e
cargo test --test basic_block_split_ir_split
cargo test --test resolve_declare_no_import_strict_zero

# ── L3：全量测试（需匹配工具链 + rust-src）─────────────────────────────────
OLLVM_TEST_TOOLCHAIN=1.92.0             cargo test --no-default-features --features llvm21 --locked
OLLVM_TEST_TOOLCHAIN=nightly-2026-04-02 cargo test --no-default-features --features llvm22 --locked
OLLVM_TEST_TOOLCHAIN=nightly-2026-12-05 cargo test --no-default-features --features llvm23 --locked

# Windows：加载型测试不可行，仅跑 lib 单测
cargo test --lib --no-default-features --features llvm21-link --locked

# ── 调试 ───────────────────────────────────────────────────────────────────
cargo test --test <name> -- --nocapture          # 查看测试自身的 println 输出
OLLVM_TEST_TARGET=x86_64-unknown-linux-gnu cargo test --test <name>   # 覆盖测试目标三元组
# 插件日志级别由 harness 控制：IR 测试固定 DEBUG，Cargo e2e 固定 INFO，无需手动设置 OLLVM_LOG_LEVEL

# ── 符号资产 ───────────────────────────────────────────────────────────────
cargo xtask symbols check
cargo xtask symbols fetch --platform elf \
  --root /path/to/rootfs-ubuntu --root /path/to/rootfs-alpine --ndk-dir /path/to/ndk
cargo xtask symbols fetch --platform coff --windows-root /path/to/Windows
cargo xtask symbols fetch --platform macho --macos-sdk "$(xcrun --show-sdk-path)"

# ── 在宿主工程上试跑插件（passes 取短名或长名，需 nightly）─────────────────
RUSTFLAGS="-Z llvm-plugins=/path/to/libalbedollvm.so -C passes=rl,rp,so,rd,bbs" \
OLLVM_CONFIG=/path/to/ollvm.toml \
  cargo +nightly build --release
```
