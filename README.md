<p align="center">
  <img src="assets/banner.svg" alt="Albedollvm — Rust LLVM hardening plugin" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img alt="License: MPL-2.0" src="https://img.shields.io/badge/license-MPL--2.0-3da639?"></a>
  <a href="https://github.com/AlbusPhos/albedollvm/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/AlbusPhos/albedollvm/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Rust 2024" src="https://img.shields.io/badge/rust-edition%202024-f74c00?">
  <img alt="LLVM 21-23" src="https://img.shields.io/badge/LLVM-21--23-5c6bc0?">
  <img alt="Status" src="https://img.shields.io/badge/status-experimental-f59e0b?">
</p>

<h1 align="center">Albedollvm</h1>

<p align="center">
  <strong>Rust 原生 LLVM 编译期加固和混淆插件</strong><br>
</p>

Albedollvm 是一个以 `cdylib` 形式构建的 LLVM 树外 Pass 插件，通过 rustc 的 `-Z llvm-plugins` 与 `-C passes=...` 接入 release 构建。它不修改源码、不引入运行时库，所有处理都发生在 LLVM IR 阶段。

> [!NOTE]
> 当前处于早期开发阶段（`0.x`），稳定版发布前可能存在较多破坏性变更。

> [!IMPORTANT]
> **不保证可复现构建**：本项目不追求也不保证可复现构建（reproducible builds）。各 Pass 在编译期使用运行期随机数进行多态随机化（包括基本块切分/顺序、符号与全局量命名、谓词与分发模板、MBA/仿射变体与密钥、敏感字符串擦除字节等），因此相同源码、配置、工具链与目标平台在两次构建中可能生成不同的 LLVM IR 与二进制产物。项目当前不提供 `seed` 等可复现性开关。

## 设计目标

- **配置精确驱动** — 通过 TOML 配置精确控制混淆行为。
- **非传统/标准混淆** — 持续实现更多新颖的混淆方式。
- **多态** — 对抗 TLSH 等聚类方法。

## Pass 一览

| Pass（短名） | 作用 |
|---|---|
| [`RemoveLeak`](docs/passes/remove_leak.md)（`rl`） | 清理字符串常量中的路径、密钥、panic / backtrace 提示与运行时指纹 |
| [`RustRemovePanic`](docs/passes/rust_remove_panic.md)（`rp`） | 移除 Rust panic 函数体与直接调用点，按配置终止进程 |
| [`SliceObfuscation`](docs/passes/slice_obfuscation.md)（`so`） | 按规则匹配并混淆常量数组；`level = 0` 使用传统 `obfstr`，`1..=3` 使用 `obfstr2` |
| [`ResolveDeclare`](docs/passes/resolve_declare.md)（`rd`） | 将外部函数 / 全局数据导入改写为零导入的动态符号解析桩 |
| [`BasicBlockSplit`](docs/passes/basic_block_split.md)（`bbs`） | 纯结构切分：将长基本块随机切分为多个子块并留下无条件 `br` |
| [`ControlFlowEntanglement`](docs/passes/control_flow_entanglement.md)（`cfe`） | 为无条件 / 条件 / `switch` / `invoke` 边生成不透明谓词守卫，假边指向真实块或克隆垃圾块，并支持运行期语义双胞胎分支（推荐 `bbs,cfe` 组合） |
| [`ControlFlowFlattening`](docs/passes/control_flow_flattening.md)（`cff`） | 将函数改写为 PRNG 状态机分发器，函数外 helper 推进栈上 PRNG 状态 |
| [`AntiDisassembly`](docs/passes/anti_disassembly.md)（`ad`） | 通过 `anti_disassembly!` 模板注入反反汇编内联汇编（支持 x86 / x86_64 / AArch64） |
| [`MixedBooleanArithmetic`](docs/passes/mixed_boolean_arithmetic.md)（`mba`） | 整数标量/SIMD 向量二元运算与 `eq`/`ne` 的纯 MBA 等价替换 |
| [`AffineEncoding`](docs/passes/affine_encoding.md)（`ae`） | 模 $2^n$ 仿射编码运算替换，支持逐值重编码与 PHI 边界解码 |

## 快速开始

要求：Rust `1.92+`；nightly 工具链（`-Z llvm-plugins`）；LLVM 21 ~ 23，`rs2ir` 需要匹配的 Rust 工具链（目标标准库缺失触发 `-Z build-std` 回退时还需 `rust-src`）。详见 [构建与 LLVM 版本](docs/building.md)。

```bash
cargo build --release   # 默认 llvm23；其他版本用 --no-default-features --features llvm2x
```

最小 `ollvm.toml`：

```toml
[rust_toolchain]
toolchain = "stable"

[remove_leak]
enabled = true

[rust_remove_panic]
enabled = true
mode = "trap"
```

在宿主工程上启用：

```bash
RUSTFLAGS="-Z llvm-plugins=/path/to/libalbedollvm.so -C passes=rl,rp" \
OLLVM_CONFIG=/path/to/ollvm.toml \
  cargo +nightly build --release
```

配置查找顺序为 `OLLVM_CONFIG` → 当前目录 `ollvm.toml` → 内置默认值。完整字段说明见 [配置参考](docs/configuration.md) 与 [`ollvm.toml`](ollvm.toml)。

### 交叉编译到 Windows

支持从 Linux、macOS 或 WSL2 交叉编译到 `x86_64-pc-windows-gnu`。原生 Windows 宿主无法加载插件（不链接 LLVM 时符号无法解析；静态链接 LLVM 时与宿主 `rustc` / `clang` / `opt` 的 LLVM 构成双实例并导致堆损坏）；WSL2 属于 Linux 宿主环境。完整步骤、配置与已知限制见 [Windows 交叉编译指南](docs/cross-compile-windows.md)。

## 文档

- [路线图](docs/roadmap.md)
- [各 Pass 行为与配置](docs/passes/README.md)
- [配置参考](docs/configuration.md)
- [构建与 LLVM 版本](docs/building.md)
- [Windows 交叉编译（Linux / macOS / WSL2）](docs/cross-compile-windows.md)
- [零导入构建（Linux PoC）](docs/zero-import.md)
- [测试体系](docs/testing.md)
- [项目结构](docs/architecture.md)
- [符号白名单资产](assets/symbols/README.md)
- [赞助说明](docs/sponsorship.md)
- [贡献指南](CONTRIBUTING.md) · [变更记录](CHANGELOG.md)

## 赞助 / Sponsorship

如果 Albedollvm 对你有帮助，欢迎赞助项目。当前支持以下 USDT 网络：

| 网络 | 地址 |
|---|---|
| TRON（TRC-20） | `TXWG3bKvipyrsnuPo9gUZoYxVkdS3s7K66` |
| BNB Smart Chain（BEP-20） | `0xC26FFF3FBEd5Dd0fa8d261bc2d5c32836270EB31` |

> 请务必确认转账网络与地址对应的链一致；仅发送 USDT，转错链可能导致资产无法找回。详情与风险提示见 [赞助说明](docs/sponsorship.md)。

## 许可证

本项目采用 [Mozilla Public License 2.0](LICENSE)（MPL-2.0）。
