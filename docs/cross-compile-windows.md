# 交叉编译到 Windows（Linux / macOS / WSL2）

本文说明如何从 Unix 系宿主（Linux、macOS）或 WSL2 内的 Linux 环境交叉编译 Albedollvm 处理过的 Windows 程序，以及当前已验证的范围和已知限制。

> 关键前提：**插件在构建插件的宿主上加载**。本文的宿主是 Linux、macOS 或 WSL2 中的 Linux；目标产物是 Windows 可执行文件。原生 Windows 宿主无法加载插件（见“已知限制 1”）。

## 支持范围

| 项目 | 当前状态 |
|---|---|
| Linux → Windows GNU | 支持 |
| macOS → Windows GNU | 支持 |
| WSL2 内 Linux → Windows GNU | 支持 |
| 目标三元组 | `x86_64-pc-windows-gnu` |
| 原生 Windows 宿主加载插件 | 不支持（无法加载，见“已知限制 1”） |
| `x86_64-pc-windows-msvc` | 未支持、未验证 |
| Windows ARM64 目标 | 未支持、未验证 |
| MSYS2 / Cygwin / Git Bash 作为宿主 | 不支持；其中的 `rustc.exe` 仍是 Windows 原生程序 |

当前所有 Windows 目标验证都围绕 `x86_64-pc-windows-gnu`（MinGW-w64 ABI）展开。MSVC 目标需要不同的链接器和运行库方案，本文不做承诺。

## 前置条件

### 通用要求

- Rust **nightly** 工具链：宿主 `rustc` 需要 `-Z llvm-plugins`；
- 插件的 LLVM 主版本、宿主 `rustc` 的 LLVM 主版本、`[rust_toolchain].toolchain` 的 LLVM 主版本三者一致；
- 为目标安装标准库：
  ```bash
  rustup target add x86_64-pc-windows-gnu --toolchain <toolchain>
  ```
- 如果目标标准库未安装且依赖 `rs2ir` 的 `-Z build-std` 回退，还需要 `rust-src`：
  ```bash
  rustup component add rust-src --toolchain <toolchain>
  ```

### 按宿主安装工具

| 宿主 | 交叉工具链 | 运行产物 |
|---|---|---|
| Linux | `gcc-mingw-w64-x86-64`、`g++-mingw-w64-x86-64` | Wine 或复制到 Windows |
| macOS | `brew install mingw-w64`；运行 Wine 时见 [测试体系](testing.md) | Wine 或复制到 Windows |
| WSL2 | 同 Linux（在 WSL 发行版内安装） | 复制到 Windows 盘运行，或通过 interop 调用 |

Debian / Ubuntu / WSL2 示例：

```bash
sudo apt-get install -y gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64
```

### 构建插件

宿主为 Linux、macOS 或 WSL2 时，插件使用宿主模式（`llvmNN`），由宿主 `rustc` / `opt` 提供 LLVM 符号：

```bash
# 示例：LLVM 23；先用 rustc -vV 确认宿主 LLVM 主版本
rustc +nightly-2026-12-05 -vV | grep 'LLVM version'

cargo +nightly-2026-12-05 build --release \
  --no-default-features --features llvm23
```

产物：

- Linux：`target/release/libalbedollvm.so`
- macOS：`target/release/libalbedollvm.dylib`

> `llvm*-link` 是链接模式（静态链接 LLVM），保留给独立进程混淆 / 下游项目使用，不能用于加载进宿主 `rustc` / `clang` / `opt` 的插件，也不是原生 Windows 插件加载方案。在 WSL2（Linux 宿主）中加载插件请使用 `llvmNN`，不要使用 `llvmNN-link`；原生 Windows 宿主无法加载插件的原因见“已知限制 1”。

非默认 LLVM 安装路径按 [构建与 LLVM 版本](building.md) 设置 `LLVM_CONFIG_PATH` 与 `LLVM_SYS_<suffix>_PREFIX`。

## 配置 `ollvm.toml`

交叉编译到 Windows 时，`[rust_toolchain]` 至少需要目标三元组与匹配的工具链：

```toml
[rust_toolchain]
toolchain = "nightly-2026-12-05"   # LLVM 主版本必须与插件一致
target = "x86_64-pc-windows-gnu"   # 必须与 Cargo --target 一致
allocator = "talc"
# target_dir 在 Unix / WSL 上必须是 POSIX 绝对路径，不能写 Windows 盘符或 UNC 路径

[remove_leak]
enabled = true

[rust_remove_panic]
enabled = true
mode = "trap"
```

要点：

- `target` 必须显式设置，并且与 `cargo --target` 完全一致。依赖 `rs2ir` 的 Pass 会用它生成目标一致的运行期桩；不一致时会在链接前告警并跳过相关改写。
- `target_dir` 在非 Windows 宿主上只接受 POSIX 绝对路径；Windows 盘符 / UNC 路径会被拒绝并回退默认临时目录。
- `toolchain` 的 LLVM 主版本必须与插件特性（`llvm21` / `llvm22` / `llvm23`）一致。
- 完整字段说明见 [配置参考](configuration.md)。

## 交叉编译

### 直接使用 `RUSTFLAGS`

```bash
export RUSTFLAGS="-Z llvm-plugins=/abs/path/libalbedollvm.so -C passes=rl,rp -C target-feature=+crt-static"
OLLVM_CONFIG=/abs/path/ollvm.toml \
  cargo +nightly-2026-12-05 build --release \
  --target x86_64-pc-windows-gnu
```

- macOS 上插件路径为 `libalbedollvm.dylib`；
- 使用绝对路径；路径含空格时注意整个 `RUSTFLAGS` 字符串的引号与拆分规则；
- `-C target-feature=+crt-static` 让 Rust/CRT 侧静态链接，减少对 MSVC/MinGW CRT DLL 的依赖，但 C/C++ 依赖可能仍引入 MinGW 运行库（见下节）；
- 产物位于 `target/x86_64-pc-windows-gnu/release/<name>.exe`。

### 使用 `.cargo/config.toml`（可选）

```toml
[target.x86_64-pc-windows-gnu]
linker = "x86_64-w64-mingw32-gcc"
rustflags = [
  "-Z", "llvm-plugins=/abs/path/libalbedollvm.so",
  "-C", "passes=rl,rp",
  "-C", "target-feature=+crt-static",
]
```

`RUSTFLAGS` 环境变量会覆盖这里的 `rustflags`；按需选择一种方式。

### 含 C/C++ 依赖的工程

`cxx`、`zstd-sys` 等依赖会编译 C/C++ 目标文件。需要让 `cc` 找到交叉编译器：

```bash
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
```

运行时若提示缺少 MinGW 运行库，把对应 DLL 放在 exe 同目录：

- `libstdc++-6.dll`
- `libgcc_s_seh-1.dll`
- `libwinpthread-1.dll`

这些 DLL 来自 MinGW 安装（例如 `x86_64-w64-mingw32-g++ -print-file-name=libstdc++-6.dll`）。也可以评估静态链接 C++ 运行库，但可能与显式动态链接的依赖冲突。

## 运行与验证

### Linux / macOS

可以直接复制 `.exe` 到 Windows 运行，或在本地用 Wine 做初步验证：

```bash
wine target/x86_64-pc-windows-gnu/release/<name>.exe
```

Wine 只用于快速反馈；最终验证应在真实 Windows 上进行。

### WSL2

推荐流程：

1. 在 WSL2 的 ext4 文件系统（例如 `~/project`）中构建，避免 `/mnt/c` 等 9p 挂载拖慢 Cargo 构建；
2. 将产物复制到 Windows 可见目录：
   ```bash
   cp target/x86_64-pc-windows-gnu/release/<name>.exe /mnt/c/Users/<user>/Desktop/
   ```
3. 在 Windows PowerShell 中运行：
   ```powershell
   & "$env:USERPROFILE\Desktop\<name>.exe"
   ```
   或在 WSL2 中通过 interop 调用：
   ```bash
   cmd.exe /c "$(wslpath -w /mnt/c/Users/<user>/Desktop/<name>.exe)"
   ```

若程序依赖 MinGW 运行库，请同时复制 DLL 到 exe 同目录。不要把只存在于 WSL ext4 的产物长期通过 `\\wsl.localhost\...` UNC 路径直接运行；遇到加载或路径问题时先复制到 `/mnt/<drive>/...`。

## 已知限制

1. **原生 Windows 宿主无法加载插件。** 不链接 LLVM（`llvmNN`）时，Windows 没有未解析符号解析机制，插件引用的 LLVM 符号无法解析；静态链接 LLVM（`llvmNN-link`）时，插件内的 LLVM 副本又与宿主 `rustc` / `clang` / `opt` 自带的 LLVM 构成双实例，导致对象所有权与堆损坏。两条路径均不可行，请在 Linux、macOS 或 WSL2 的 Linux 宿主中加载插件；`llvm*-link` 仅保留给独立进程混淆 / 下游项目使用。
2. **仅覆盖 Windows GNU 目标。** `x86_64-pc-windows-msvc` 与 Windows ARM64 未验证。
3. **WSL 是 Linux 宿主。** 在 WSL2 中使用 `llvmNN` 宿主模式，不要使用 `llvmNN-link`；`target_dir` 必须是 POSIX 路径。WSL1、MSYS2、Git Bash 不在支持范围内。
4. **LLVM 主版本三方一致。** 插件特性、加载插件的宿主 `rustc` / `opt`、`[rust_toolchain].toolchain` 必须匹配；否则可能加载失败或跳过注入。
5. **`rs2ir` 目标必须一致。** 未设置 `[rust_toolchain].target` 时，交叉编译中的 Pass 会检测到 target triple / DataLayout 不一致并跳过。
6. **Windows 目标的功能限制：**
   - `resolve_declare.stub_mem_builtins` 在 Windows 目标上不启用；
   - 严格零导入流程目前仅针对 Linux ELF，Windows PE 的导入收敛不等同于严格零导入（暂未验证）；
   - `anti_disassembly` 只支持 x86 / x86_64 / AArch64，Windows GNU x86_64 属于当前验证范围。
7. **CRT 与 MinGW 运行库是两件事。** `+crt-static` 不能自动消除 C++ 依赖带来的 `libstdc++-6.dll` 等动态依赖。
8. **Wine 不等同于 Windows。** 系统 API、加载器、运行库和 ABI 边界行为可能有差异，发布前请在真实 Windows 上运行。

## 故障排查

| 症状 | 排查方向 |
|---|---|
| 找不到 `llvm-config` 或 LLVM 查找失败 | 检查 `LLVM_CONFIG_PATH`、`LLVM_SYS_*_PREFIX` 与启用的 `llvmNN` 特性是否对应 |
| `cannot find -lgcc` / C++ 链接错误 | 安装 `g++-mingw-w64-x86-64`，设置 `CXX_x86_64_pc_windows_gnu` 与 target linker |
| 运行时报缺少 `libstdc++-6.dll` 等 | 从 MinGW 安装复制运行库到 exe 同目录 |
| 日志提示 target triple 不一致 / 跳过 | 检查 `[rust_toolchain].target` 与 `--target` 是否一致 |
| 目标标准库缺失 | `rustup target add x86_64-pc-windows-gnu --toolchain <toolchain>` |
| WSL 构建很慢 | 把源码和 target 放到 WSL 的 ext4 文件系统，而不是 `/mnt/*` |
| WSL 产物无法运行 | 复制到 `/mnt/c/...` 或 `/mnt/d/...` 后再运行，并补齐依赖 DLL |

相关文档：[构建与 LLVM 版本](building.md)、[配置参考](configuration.md)、[测试体系](testing.md)、[零导入构建（Linux PoC）](zero-import.md)。
