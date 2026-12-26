# 测试体系

测试按“一个文件 = 一个测试目标 = 一个 `#[test] fn run()`”组织：

```text
tests/passes/<pass>/test_<layer>_<scenario>.rs
```

Cargo 目标名统一为 `<pass>_<layer>_<scenario>`；场景配置就近内联，公共 harness 位于 `tests/common/mod.rs`。公共 harness 通过 `object` crate 统一解析 ELF / PE / Mach-O 编译产物的导入表（含 Mach-O fat），不依赖外部 `nm`。规范性要求（测试命名、必选文件、`[[test]]` 注册、日志契约等）见 [CONTRIBUTING.md](../CONTRIBUTING.md)。

## Harness 构建与执行约定

- 所有嵌套 Cargo build 均带 `--locked`：插件构建与 `demo_cargo` / `stress_cargo` 端到端构建使用仓库根、各 `demo_cargo` 与 `stress_cargo` 已提交的 `Cargo.lock`；更新依赖时必须同步锁文件。target 目录未失效时先执行的 `cargo clean -p <package>` 不需要锁文件。
- 测试构建注入的 rustflags 统一通过 `CARGO_ENCODED_RUSTFLAGS`（`\x1f` 分隔的独立参数）传递并移除 `RUSTFLAGS`，同时保留宿主已有的 `CARGO_ENCODED_RUSTFLAGS`（或按空白拆分宿主 `RUSTFLAGS`）；因此插件路径含空格或非 ASCII 字符也不会被拆坏。
- harness 的构建、`opt` 与产物进程均带超时保护：`opt` 运行 300 秒，插件构建 / 端到端 Cargo 构建 1800 秒，`cargo clean` 300 秒，demo 运行 120 秒，压测运行 600 秒。超时会强制终止子进程并在错误中包含已捕获 stdout / stderr 的尾部；管道由独立线程持续排空，避免输出写满阻塞子进程。
- 端到端构建目录为 `target/test-<package>-llvm<LLVM_VERSION_MAJOR>-<suite_tag>`。插件 mtime、`CACHEDIR.TAG` 或 `.config_stamp` 任一变化（含 `profile` / `passes` / `target` / 编码后的 rustflags / Cargo features / `no_default_features` / 配置文件内容的 FNV-1a 哈希；未传内联 TOML 时读取根 `ollvm.toml` 内容参与哈希）会删除并重建整个 target 目录；未变化时仅执行 `cargo clean -p <package> --profile ... --target ...` 清理待测 crate，保留依赖缓存。
- Cargo 效果 / 压测 / 交叉编译测试必须通过 `Some(toml)` 传入最小内联 TOML（含 `[rust_toolchain] toolchain = "__TEST_TOOLCHAIN__"`，交叉用例另写与构建 target 一致的 `target = "x86_64-pc-windows-gnu"`），不要依赖仓库根 `ollvm.toml`；内联配置需显式保留测试期望的 Pass 行为与规则。
- 目标三元组默认取 `rustc -vV` 的 `host:`（musl 发行版、自定义 rustc 等环境无法用编译期 `cfg!` 穷举），rustc 不可用时才按宿主平台映射回退；可用 `OLLVM_TEST_TARGET` 覆盖，Windows GNU 交叉测试显式传入 `x86_64-pc-windows-gnu`。harness 将 `OLLVM_TEST_TARGET` 原样作为 Cargo `--target` 传入，必须为合法目标三元组（非法值由插件内部忽略的保证仅适用于插件侧）。
- IR 用例在内联 TOML 中显式声明 `[rust_toolchain].target` 时，`run_opt` 会移除子进程继承的 `OLLVM_TEST_TARGET`，避免 CI / 宿主全局变量覆盖用例目标；未声明目标的 IR 用例以及 Cargo e2e / 交叉构建仍按宿主默认或 harness 注入的 `OLLVM_TEST_TARGET` 执行。

## 测试分层

| 测试层 | 存放位置 | 核心职责 | 触发时机 |
|---|---|---|---|
| IR 级 | `tests/passes/<pass>/demo_llvm_ir/` + `test_ir_*.rs` | 验证 IR 变换形态、跳过条件、配置开关；通过 `opt-<LLVM_VERSION_MAJOR>`（如 `opt-23`）加载插件运行指定 Pass | 每次改动 IR 生成或改写逻辑 |
| Cargo 效果 | `demo_cargo/` + `test_cargo_e2e.rs` | 验证编译期与运行期可见效果（字符串擦除、运行期解密、panic 终止、导入表收敛、零导入等） | 每次改动用户可见功能 |
| 交叉编译 | `demo_cargo/` + `test_cargo_cross_{linux,macos}_x86_64-pc-windows-gnu.rs` | 以 `x86_64-pc-windows-gnu` 交叉编译每个 Pass 的 demo，在 Linux / macOS 上通过 Wine 运行验证效果与运行期正确性；部分 Pass 另做 PE 静态断言 | 改动 Cargo 构建、目标平台相关代码或 Pass 行为时 |
| WSL2 交叉运行 | `demo_cargo/` / `stress_cargo` + `test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_{e2e,stress}.rs` | 在 WSL2（Linux 宿主）中加载插件并交叉编译 `x86_64-pc-windows-gnu`，产物经 interop 在真实 Windows 上运行；由 `albedollvm_wsl2` cfg 门控 | 改动 Windows 目标行为或 WSL2 CI 时 |
| 语义压测 | `tests/samples/stress_cargo` + `test_cargo_stress.rs` | 验证**不破坏程序语义**：控制流与 PHI、并发与 TLS、原子操作、FFI 与 C++ 桥接、内联汇编、SIMD、unwind、正则与压缩、本地 HTTP 服务、内嵌字节码 VM/解释器 | 每次改动 Pass 本体或共享 `ir_utils` |

- `demo_cargo` 是各 Pass 独立的最小 Cargo 工程，使用与所选 LLVM 版本匹配的 Rust 工具链（自动探测，可用 `OLLVM_TEST_TOOLCHAIN` 覆盖）编译。
- `-Z build-std` 仅在目标标准库未安装时启用（按 `(toolchain, target)` 探测 `<target-libdir>` 并进程内缓存），因此宿主目标用例通常无需 `rust-src`；交叉目标缺少标准库时仍会回退到 `-Z build-std`。设置 `OLLVM_TEST_FORCE_BUILD_STD=1` 可强制启用，CI 的 Linux LLVM 21 任务据此保留全量 build-std 覆盖；`resolve_declare` 的零导入 / 动态符号差分 / `stub_mem_builtins` 用例自身也会强制 `-Z build-std`，因为插件只能改写被编译进 run 的标准库 CGU，预编译 std 中的 libc 引用不会经过插件。`rs2ir` 为 `stub_mem_builtins` 等内部编译路径注入 `RUSTC_BOOTSTRAP=1`，因此 stable 工具链配合 `rust-src` 也可生成 mem IR。
- `stress_cargo` 是独立于所有 Pass 的真实负载工程，使用 `gate` profile：`opt-level = 3` + fat LTO + 单 CGU + `panic = "unwind"`。
- `stress_cargo` 默认开启 `panic-probes` feature（含依赖 `catch_unwind` 的探测项）；会剥离 panic 机制的 Pass（如 `rust_remove_panic`）压测时需用 `--no-default-features` 关闭。

## Linux 零导入测试

`tests/passes/resolve_declare/test_no_import_allow_crt.rs` 与 `test_no_import_strict_zero.rs`：

- `allow_crt`：允许 Pass 触及不到的 CRT 符号，验证其余导入全部消除；
- `strict_zero`：`-nostartfiles` + `demo_cargo_nostartfiles` 的自定义 naked `_start`，验证未定义动态符号严格为空（由 harness 通过 `object` crate 解析导入表，不依赖外部 `nm`），用于评估 shellcode / 极限受限环境。

这两个用例必须跑在纯 Rust 的最小 demo 上：压测样例链接了 C/C++ 目标文件（`zstd-sys`、cxx 桥接），其中的 libc 调用不经过 rustc，Pass 无法触及。

## Linux / macOS → Windows 交叉编译测试

本节描述仓库测试 harness 的交叉用例；用户工程从 Linux / macOS / WSL2 交叉编译到 Windows 的步骤与限制见 [Windows 交叉编译指南](cross-compile-windows.md)。

每个 Pass 目录提供 Linux 与 macOS 两个目标为 `x86_64-pc-windows-gnu` 的 Wine 交叉编译用例（WSL2 专用用例见下节）：
- `test_cargo_cross_linux_x86_64-pc-windows-gnu.rs`（Cargo 目标名 `<pass>_cargo_cross_linux_x86_64_pc_windows_gnu`）：`#![cfg(target_os = "linux")]` 门控；构建 PE 后由 harness 自动通过 `wine` / `wine64` 运行，验证效果与运行期正确性。
- `test_cargo_cross_macos_x86_64-pc-windows-gnu.rs`（Cargo 目标名 `<pass>_cargo_cross_macos_x86_64_pc_windows_gnu`）：`#![cfg(target_os = "macos")]` 门控；构建 PE 后同样由 harness 调用 Wine 运行，部分用例另保留 PE 静态效果断言。
- harness 为非 Windows 宿主上的 `.exe` 自动选择 Wine（`wine` / `wine64` / `wine64-stable`）；跨目标构建由 harness 注入 `OLLVM_TEST_TARGET` 保证 rs2ir 目标一致（使用自有 TOML 的用例也应保持 `[rust_toolchain] target` 与构建 target 一致）。
- 各 Pass 验证内容与对应 `test_cargo_e2e.rs` 对齐：`remove_leak` / `slice_obfuscation` 检查 PE 中明文擦除与运行期解密，`rust_remove_panic` 检查 Wine 下的异常终止与无 panic 文本，`resolve_declare` 检查 PE 导入表差分与运行期 ABI 自检，`basic_block_split` 检查纯切分语义自检，`control_flow_entanglement` 检查谓词桩链接与完整语义自检，`anti_disassembly` 检查 x86_64 交叉构建下的运行期语义（AArch64 模板编译与 IR 注入由 `test_ir_aarch64` 覆盖），`control_flow_flattening` 检查平坦化后的递归 / 循环 / 多线程语义自检与 PRNG helper 的 Windows 链接，`mixed_boolean_arithmetic` 检查纯 MBA 标量/向量替换后的完整语义自检，`affine_encoding` 检查仿射编码与边界解码后的完整语义自检。
- 跨目标运行时，测试 harness 会向 `rs2ir` 注入与本次构建一致的 `OLLVM_TEST_TARGET`；若目标工具链未安装对应目标标准库，`rs2ir` 会自动回退到 `-Z build-std`（`allocator = "std"` 时含 `std`），仅需 `rust-src`。
- 本机依赖：
  - Linux：Wine 与 MinGW-w64 交叉链接器，例如 Debian / Ubuntu：
    `sudo apt-get install -y wine wine64 gcc-mingw-w64-x86-64`；
  - macOS：Homebrew MinGW-w64（`brew install mingw-w64`）与 Wine。Homebrew 的 `wine-stable` cask 自 2026-09-01 起因 Gatekeeper 校验失败被禁用，`--no-quarantine` 也已移除，需从
    [Gcenx/macOS_Wine_builds](https://github.com/Gcenx/macOS_Wine_builds/releases) 手动安装 x86_64 Wine，并将 `Wine Staging.app/Contents/Resources/wine/bin` 加入 `PATH`；Apple Silicon 另需 Rosetta 2。
- CI 的 Linux 测试任务安装 Wine 与 MinGW-w64；macOS 测试任务安装 `mingw-w64`、Rosetta 2 与 Gcenx Wine 11.23（含 GStreamer）。
- 单跑示例：
  `cargo test --test remove_leak_cargo_cross_linux_x86_64_pc_windows_gnu`、
  `cargo test --test remove_leak_cargo_cross_macos_x86_64_pc_windows_gnu`。

## WSL2：Linux 构建 + Windows 原生运行

每个 Pass 另提供 `test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_{e2e,stress}.rs`（Cargo 目标名 `<pass>_cargo_cross_windows_wsl2_x86_64_pc_windows_gnu_{e2e,stress}`），只在 WSL2 中运行：

- 文件级门控为 `#![cfg(all(target_os = "linux", target_arch = "x86_64", albedollvm_wsl2))]`；`albedollvm_wsl2` 由根 `build.rs` 在 `OLLVM_TEST_WSL2` 存在时通过 `cargo:rustc-cfg` 设置，普通 Linux / macOS / Windows 构建不会定义。
- 插件在 WSL2 的 Linux rustc 中加载，目标为 `x86_64-pc-windows-gnu`；与 Wine 交叉测试不同，产物通过 `OLLVM_TEST_WINDOWS_RUNNER=interop` 交给**真实 Windows** 执行（`cmd.exe` + 文件重定向，规避 WSL interop 的管道 EOF 与路径问题）。
- 产物先复制到 `OLLVM_TEST_WINDOWS_STAGE_DIR` 指定的 Windows 可见目录；MinGW 运行库（`libstdc++-6.dll` 等）由 harness 通过 `x86_64-w64-mingw32-g++ -print-file-name=` 查询并自动复制到产物目录。
- e2e 用例以对应 Linux 交叉用例为基线（含 PE 静态断言），stress 用例复用各 Pass 的 `test_cargo_stress.rs` 配置并显式传入 Windows GNU 目标。
- 该层验证 **Windows 目标产物**的运行期语义，不验证 Windows 宿主的插件加载：原生 Windows 宿主无法加载插件（不链接 LLVM 时符号无法解析；静态链接 LLVM 时与宿主 LLVM 构成双实例并堆损坏），原生 Windows 任务仍只运行 `--lib`，`llvm*-link` 仅保留给独立进程混淆 / 下游项目使用（见 [Windows 交叉编译指南](cross-compile-windows.md)）；原生 Windows 上 `run_opt` / `get_plugin_dylib` 会直接给出错误与指引，而不是尝试加载插件。
- CI 任务 `WSL2 test windows-2025` 在 `windows-2025` 镜像上导入 Ubuntu 24.04 WSL2 发行版并运行；可在提交信息中使用 `[TEST_PASSES ...]` 缩小到对应 Pass。

## 工具链自动探测与 LLVM 版本

> 项目支持范围为 LLVM 21 ~ 23。`resolve_declare` / `slice_obfuscation` / `anti_disassembly` / `control_flow_entanglement` / `control_flow_flattening` 的测试会调用 `rs2ir`，其临时工程依赖要求 Rust 1.92+；LLVM 21 ~ 23 都有满足条件的匹配工具链，因此三版均可运行完整测试。`slice_obfuscation` 压测按 `module` 规则混淆样例自身的全部常量数组，避免 `other_pct = 100` 全量抽样在大依赖（如 `gimli`）上触发数分钟的单次 IR 合成。

工具链自动探测优先使用 `OLLVM_TEST_TOOLCHAIN`（会校验 LLVM 主版本）；未设置时通过 `rustup toolchain list` 枚举本机工具链，按 `tests/common/toolchain.rs` 的 LLVM ↔ Rust 规则表排序，再用 `rustc -vV` 实测裁决。匹配 LLVM 但缺少 `rust-src` 时，不触发 `rs2ir` / `-Z build-std` 的纯 IR 测试仍可运行；需要 `rust-src` 的场景（`stub_mem_builtins`、目标标准库缺失时的 `-Z build-std` 回退）会给出 `rustup component add rust-src` 的安装提示。

## 常用命令

```bash
cargo test                                      # 默认 llvm23
cargo test --no-default-features --features llvm22
cargo test --test resolve_declare_ir_thunk_fallback    # 单个 IR 场景
cargo test --test resolve_declare_cargo_e2e            # 单个 Cargo 效果验证
cargo test --test resolve_declare_no_import_strict_zero

# 自动探测失败或需要固定工具链时：
OLLVM_TEST_TOOLCHAIN=nightly-2026-04-02 \
  cargo test --no-default-features --features llvm22

# 本地预览 CI 定向测试范围：
cargo xtask ci-test-plan --message "[TEST_PASSES basic_block_split]"

# WSL2 内手动运行单个 Windows GNU 交叉用例（stage 目录须为 Windows 可见路径）：
OLLVM_TEST_WSL2=1 \
OLLVM_TEST_WINDOWS_RUNNER=interop \
OLLVM_TEST_WINDOWS_STAGE_DIR=/mnt/c/Windows/Temp \
  cargo test --test remove_leak_cargo_cross_windows_wsl2_x86_64_pc_windows_gnu_e2e
```

`cargo xtask ci-test-plan` 在无标记（全量计划）路径同样会动态扫描 `tests/passes/*` 与 `Cargo.toml` 中的 `[[test]]` 注册，发现未注册测试文件、缺失测试文件、未注册目录或缺失 target 时直接失败。

本地完整验证层级（L0~L3）、CI 矩阵与平台限制见 [CONTRIBUTING.md](../CONTRIBUTING.md) 与 [building.md](building.md)。
