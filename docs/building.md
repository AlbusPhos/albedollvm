# 构建与 LLVM 版本支持

Albedollvm 通过 Cargo 特性选择 LLVM 主版本，支持 LLVM 21 ~ 23，默认启用 `llvm23`。

## LLVM 特性

| Cargo 特性 | LLVM | `llvm-sys` 前缀环境变量 | CI 钉版测试工具链 | 备注 |
|---|---|---|---|---|
| `llvm21` | 21 | `LLVM_SYS_211_PREFIX` | `1.92.0`（= MSRV） | 原生 Windows CI 以 `llvm21-link` 做编译检查 |
| `llvm22` | 22 | `LLVM_SYS_221_PREFIX` | `nightly-2026-04-02` | |
| `llvm23`（默认） | 23 | `LLVM_SYS_231_PREFIX` | `nightly-2026-12-05` | macOS 全量测试使用此版本 |

- 每次构建**必须且只能启用一个** `llvm*` 特性；同时启用多个或全部不启用都会在编译期得到明确错误。
- `llvm21` / `llvm22` / `llvm23` 是宿主模式：插件不链接 LLVM，由加载它的 `rustc` / `opt` 提供符号，适用于 Linux、macOS、WSL2 等 Unix 系宿主。
- `llvm21-link` / `llvm22-link` / `llvm23-link` 是链接模式：把 LLVM 静态链接进插件，保留给独立进程混淆 / 下游项目（进程内不与宿主共享 LLVM 实例）使用；不能作为加载进宿主 `rustc` / `clang` / `opt` 的插件构建选项（双 LLVM 实例会导致对象所有权与堆损坏），也不是原生 Windows 宿主插件加载方案。
- 交叉编译用户工程到 Windows 的步骤与限制见 [Windows 交叉编译指南](cross-compile-windows.md)。
- `inkwell` 及与版本匹配的 `llvm-sys` 互操作层始终启用。
- 当前绑定的 LLVM 主版本可通过 `llvm_pass::LLVM_VERSION_MAJOR` 获取。
- 插件、宿主 `opt` / `rustc` 与 `[rust_toolchain] toolchain` 三者的 LLVM 主版本必须一致（该约束实际用于启用 rs2ir 的 Pass 及其运行期桩）。
- 使用依赖 `rs2ir` 的 Pass（`slice_obfuscation`、`resolve_declare`、`control_flow_entanglement` 谓词桩、`control_flow_flattening` PRNG helper、`anti_disassembly` 模板）时，`[rust_toolchain] toolchain` 的 LLVM 主版本必须与插件一致；启用 `stub_mem_builtins` 或需要 `-Z build-std` 回退（如目标标准库未安装的交叉构建）时，还需在该工具链安装 `rust-src`（`stub_mem_builtins` 等内部编译路径会注入 `RUSTC_BOOTSTRAP=1`，stable 工具链亦可）。

## 构建命令

```bash
# 默认 LLVM 23
cargo build --release

# 切换到 LLVM 21
cargo build --release --no-default-features --features llvm21

# 非标准安装路径；inkwell 会独立查找 llvm-sys，需同时设置 LLVM_SYS_<ver>_PREFIX
LLVM_CONFIG_PATH=/opt/llvm-22/bin/llvm-config \
LLVM_SYS_221_PREFIX=/opt/llvm-22 \
  cargo build --release --no-default-features --features llvm22
```

- `llvm-config-{version}` 不存在时可通过 `LLVM_CONFIG_PATH` 显式指定；
- `LLVM_SYS_*_PREFIX` 映射为 `211` / `221` / `231`；
- 原生 Windows 宿主无法加载插件：不链接 LLVM 时 Windows 没有未解析符号解析机制，LLVM 符号无法解析；静态链接 LLVM 时插件内的副本与宿主 `rustc` / `clang` / `opt` 自带的 LLVM 构成双实例，会造成对象所有权与堆损坏。原生 Windows 任务仅运行 `cargo test --lib`（CI 使用 `llvm21-link` 满足 Windows 链接，不代表支持插件加载）；Windows 目标产物由 Linux / macOS 交叉测试与 WSL2 任务覆盖。用户工程从 Linux / macOS / WSL2 交叉编译到 Windows 见 [交叉编译指南](cross-compile-windows.md)。

## rs2ir 构建与缓存

- 临时 Cargo 工程清单包含空 `[workspace]` 表，避免 `target_dir` 位于其他 workspace 内时被误判为成员。
- 构建根目录、共享 `target_cache` 与临时单元目录都会 canonicalize 并校验包含关系；单元目录通过 `fs::create_dir` 独占创建，名称冲突时换名重试；`target_cache` 与清理路径拒绝符号链接，产物清理只按当前单元前缀删除对应文件，不删除整个 `<triple>` 目录。
- 锁缓存路径为 `target_cache/Cargo.lock.<allocator>[-x<fnv1a64>].cache`：`extra_deps` 内容按 FNV-1a 64 稳定哈希隔离，不同额外依赖（谓词、控制流平坦化各随机族、反反汇编模板）不会互相覆盖锁缓存。
- 恢复非空有效锁缓存后以 `--locked` 构建；若构建失败则记录告警，删除锁缓存与工程内 `Cargo.lock`，去掉 `--locked` 重试一次并重新写回缓存；首次无锁缓存时正常解析并原子落盘。锁缓存、`compiler_builtins::mem` IR 缓存均通过同目录临时文件 + rename 写入，损坏或为空的缓存会被清理后重建。
- `mem_builtins` 缓存读取时校验非空、包含 `define` 特征与至少一个期望的 mem/str 符号；进程内只缓存成功结果，失败可重试。
- cargo 构建与 `rustc --print sysroot` / `--print target-libdir` 等探测命令统一带 600 秒超时；超时终止子进程并在错误中附带 stderr 尾部。
- `OLLVM_TEST_TARGET` 必须通过 Target Triple 正则校验（拒绝路径分隔符、`..`、绝对路径等），非法值记录警告并忽略，回退到配置 `target` 或宿主。
- 链接临时 IR 前为源模块的函数与全局变量定义直接写入 `!guid`；GUID 与 LLVM `GlobalValue::getGUID()` 对齐：外部链接取名称 MD5 摘要前 8 字节的小端 u64（不把 0 映射为 1），`Internal` / `Private` 链接先去除名称前导 `\x01` 并拼接源文件名与 `;` 后再取 MD5 低 64 位。

## 符号资产构建期校验

`build.rs` 与 `cargo xtask symbols check` 执行一致的校验：纯 ASCII、LF 换行、末尾换行、无空行、严格字节序递增（排序且无重复）、C ABI / COFF 符号格式、最低条数，并按 `deny-exact.txt` / `deny-prefixes.txt` 拒绝禁止符号；`deny-*` 文件变化同样触发重建。

LLVM 安装前缀环境变量由启用的 Cargo 特性决定：`llvm21` / `llvm21-link` 使用 `LLVM_SYS_211_PREFIX`，`llvm22` / `llvm22-link` 使用 `LLVM_SYS_221_PREFIX`，`llvm23` / `llvm23-link` 使用 `LLVM_SYS_231_PREFIX`；`build.rs` 通过 `CARGO_FEATURE_*` 检测并输出对应的 `cargo:rerun-if-env-changed`，macOS 上据此写入 LLVM 库 rpath。

## 持续集成

`.github/workflows/ci.yml` 在 push / pull request 到 `main` 时执行以下验证（不含发布）：

- `cargo deny check` 供应链门禁（`deny.toml`：advisories / bans / licenses / sources）；
- `rustfmt` 格式检查与 `symbols` 资产校验；
- LLVM 21 ~ 23 的矩阵化 `cargo check --all-targets` 与 `clippy -D warnings`（Linux 覆盖 LLVM 21/22/23；Windows 仅以 `llvm21-link` 覆盖 LLVM 21 编译检查，不支持原生插件加载；macOS check 仅 LLVM 21）；
- 平台测试矩阵：Linux 覆盖 LLVM 21/22/23，Windows 覆盖 LLVM 21（`windows-2025` 镜像，`llvm21-link`，原生仅运行 `cargo test --lib`，不支持原生插件加载），macOS 全量测试覆盖 LLVM 23（check 任务覆盖 LLVM 21）；各平台安装与 LLVM 主版本匹配的 Rust 工具链及 `rust-src`，Linux / macOS 还运行 Cargo 端到端测试与 Linux / macOS → Windows 交叉编译测试（Linux 任务安装 `wine` / `wine64` 与 `gcc-mingw-w64-x86-64`，macOS 任务安装 Homebrew `mingw-w64`、Rosetta 2 与 Gcenx Wine）；另有 `WSL2 test windows-2025` 任务：在 WSL2 中加载插件、交叉编译 Windows GNU 产物并通过 interop 在真实 Windows 上运行 e2e / stress；
- 所有 push（含 `main`）与 PR 的提交信息包含 `[TEST_PASSES pass1,pass2]` 时，各平台仅运行对应 Pass 的集成测试（定向模式不运行 `--lib` 与 `tests/toolchain_rules.rs`，且没有 WSL2 目标时跳过 WSL2 任务）；无标记或手动触发执行全量测试；
- MSRV `1.92` + LLVM 21 的 `cargo check`（Rust 1.92 自带 LLVM 21，MSRV 任务与宿主 LLVM 保持一致），以及 LLVM 23 下的 `cargo doc -D warnings`。

本地分级验证命令、工具链探测规则与测试体系见 [CONTRIBUTING.md](../CONTRIBUTING.md) 与 [testing.md](testing.md)；用户工程的 Windows 交叉编译见 [cross-compile-windows.md](cross-compile-windows.md)。
