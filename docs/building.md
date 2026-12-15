# 构建与 LLVM 版本支持

Albedollvm 通过 Cargo 特性选择 LLVM 主版本，支持 LLVM 21 ~ 23，默认启用 `llvm23`。

## LLVM 特性

| Cargo 特性 | LLVM | `llvm-sys` 前缀环境变量 | CI 钉版测试工具链 | 备注 |
|---|---|---|---|---|
| `llvm21` | 21 | `LLVM_SYS_211_PREFIX` | `1.92.0`（= MSRV） | Windows 使用 `llvm21-link` |
| `llvm22` | 22 | `LLVM_SYS_221_PREFIX` | `nightly-2026-04-02` | |
| `llvm23`（默认） | 23 | `LLVM_SYS_231_PREFIX` | `nightly-2026-12-05` | macOS 全量测试使用此版本 |

- 每次构建**必须且只能启用一个** `llvm*` 特性；同时启用多个或全部不启用都会在编译期得到明确错误。
- `inkwell` 及与版本匹配的 `llvm-sys` 互操作层始终启用。
- 当前绑定的 LLVM 主版本可通过 `llvm_pass::LLVM_VERSION_MAJOR` 获取。
- 插件、宿主 `opt` / `rustc` 与 `[rust_toolchain] toolchain` 三者的 LLVM 主版本必须一致。
- 使用 `stub_mem_builtins` 或 `basic_block_split` 的不透明谓词桩时，`[rust_toolchain] toolchain` 还需安装 `rust-src`。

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
- Windows 使用 `llvm21-link` 等 `llvm*-link` 特性，因双 LLVM 实例限制，加载型测试不可行（详见 [CONTRIBUTING.md](../CONTRIBUTING.md) 的平台限制）。

## 持续集成

`.github/workflows/ci.yml` 在 push / pull request 到 `main` 时执行以下验证（不含发布）：

- `rustfmt` 格式检查与 `symbols` 资产校验；
- LLVM 21 ~ 23 全矩阵的 `cargo check --all-targets` 与 `clippy -D warnings`；
- LLVM 21 ~ 23 的完整测试矩阵：安装与 LLVM 主版本匹配的 Rust 工具链及 `rust-src`，运行全部单元测试、IR 测试、Cargo 端到端测试与 Linux / macOS → Windows 交叉编译测试（Linux 任务安装 `wine` / `wine64` 与 `gcc-mingw-w64-x86-64`，macOS 任务安装 Homebrew `mingw-w64`、Rosetta 2 与 Gcenx Wine）；
- PR 最新提交或非 `main` 分支 push 的提交信息包含 `[TEST_PASSES pass1,pass2]` 时，仅运行对应 Pass 的集成测试；`main` push / 无标记 / 手动触发仍执行全量测试；
- MSRV `1.92` + LLVM 23 的 `cargo check`，以及 LLVM 23 下的 `cargo doc -D warnings`。

本地分级验证命令、工具链探测规则与测试体系见 [CONTRIBUTING.md](../CONTRIBUTING.md) 与 [testing.md](testing.md)。
