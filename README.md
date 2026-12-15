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

<p align="center">
  <code>RemoveLeak</code> · <code>RustRemovePanic</code> · <code>TOML</code> 配置 · 无运行时依赖
</p>

---

Albedollvm 是一个以 `cdylib` 形式构建的 LLVM 树外 Pass 插件，通过 rustc 的 `-Z llvm-plugins` 与 `-C passes=...` 接入 release 构建。它不修改源码、不引入运行时库，所有处理都发生在 LLVM IR 阶段。


> [!NOTE]
> 当前处于早期开发阶段。

## 设计目标/哲学

- **配置精确驱动** -- 通过toml配置精确配置混淆行为
- **非传统/标准混淆** -- 计划实现更多新颖的混淆方式
- **多态** -- 对抗tlsh等聚类方法

## LLVM 版本支持（21 ~ 23）

项目通过 Cargo 特性选择 LLVM 主版本，默认 `llvm23`：

| 特性 | LLVM |
|------|------|
| `llvm21` | 21 |
| `llvm22` | 22 |
| `llvm23`（默认） | 23 |

每次构建必须且只能启用一个 `llvm*` 特性；同时启用多个或全部不启用都会得到明确的编译错误。
`inkwell` 及与版本匹配的 `llvm-sys` 互操作层始终启用。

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

`llvm-config-{version}` 不存在时可通过 `LLVM_CONFIG_PATH` 显式指定；`LLVM_SYS_*_PREFIX`
映射为 `211` / `221` / `231`。当前绑定版本可通过
`llvm_pass::LLVM_VERSION_MAJOR` 获取。插件、宿主 `opt` / `rustc` 与
`[rust_toolchain] toolchain` 三者的 LLVM 主版本必须一致。

## 持续集成

`.github/workflows/ci.yml` 在 push / pull request 到 `main` 时执行以下验证（不含发布）：

- `rustfmt` 格式检查；
- LLVM 21 ~ 23 全矩阵的 `cargo check --all-targets` 与 `clippy -D warnings`；
- LLVM 21 ~ 23 的完整测试矩阵：安装与 LLVM 主版本匹配的 Rust 工具链及 `rust-src`，
  运行全部单元测试、IR 测试和 Cargo 端到端测试；PR 最新提交或非 `main` 分支 push
  的提交信息包含 `[TEST_PASSES pass1,pass2]` 时仅运行对应 Pass 的集成测试，
  `main` push / 无标记 / 手动触发仍执行全量测试（见 `CONTRIBUTING.md`）；
- MSRV `1.92` + LLVM 23 的 `cargo check`，以及 LLVM 23 下的 `cargo doc -D warnings`。

## Pass 一览

| Pass（短名）              | 作用                                                                                                     |
|---------------------------|----------------------------------------------------------------------------------------------------------|
| `RemoveLeak` (`rl`)       | 清理字符串常量中的路径、密钥、panic / backtrace 提示与运行时指纹                                         |
| `RustRemovePanic` (`rp`)  | 移除 Rust panic 函数体与直接调用点，按配置终止进程                                                       |
| `SliceObfuscation` (`so`) | 按规则匹配并混淆常量数组；`level = 0` 使用传统 `obfstr`，`1..=3` 使用 `obfstr2`                          |
| `ResolveDeclare` (`rd`)   | 将外部函数 / 全局数据导入改写为零导入的动态符号解析桩；支持 PHI、ConstantExpr、`__imp_*` 槽与 EH funclet |
| `BasicBlockSplit` (`bbs`) | 将长基本块切分为子块并以 `lib-unknown-opaque` 谓词守卫，假分支插入克隆纯指令的垃圾块，破坏直块线性结构 |


## 系统库白名单（resolve_declare）

`rd` 的符号选择顺序是：**内置保留表 → `target_func` 规则 → `other_pct` 抽样 →
形态过滤（`dso_local` / `hidden` / 延迟加载槽）→ 系统库白名单**。白名单是最后
一道闸门，只放行 `lib-unknown-sys` 在系统库目录中实际能解析到的导出；仅存在于
静态归档、自定义库、TLS 或 Mangled 声明中的符号一律保持原导入。注意：如果
`ZSTD_*`、`BZ2_*`、`sqlite3_*` 等库已作为系统共享库安装，resolver 能解析它们，
白名单也会放行。

白名单按目标平台分区，源数据保存在
`assets/symbols/elf.symbols` / `macho.symbols` / `coff.symbols`，由
`cargo xtask symbols` 抓取、剔除、排序和校验。`build.rs` 在构建期用 LZ4
压缩到 `OUT_DIR`，编译期通过 `include_bytes!` 嵌入
`src/utils/conf/default_rules/resolve_declare_whitelist.rs`；首次查询时用
`LazyLock` 懒解压，之后使用**零分配的字节行内二分查找**，不做额外解析或索引构建。

常规开发只需校验已提交资产（不联网）：

```bash
cargo xtask symbols check
```

完整抓取由 CI 定时执行（`.github/workflows/symbols.yml`）；本地按平台运行：

```bash
# --root 可重复；建议使用干净发行版 rootfs/容器，避免开发机上的第三方库
cargo xtask symbols fetch --platform elf \
    --root /path/to/rootfs-ubuntu \
    --root /path/to/rootfs-alpine \
    --ndk-dir /path/to/ndk

cargo xtask symbols fetch --platform coff --windows-root /path/to/Windows
cargo xtask symbols fetch --platform macho --macos-sdk "$(xcrun --show-sdk-path)"
```

- ELF 扫描 `lib-unknown-sys` 的 `SYSTEM_DIRS`（`/lib*`、`/usr/lib*` 及各
  multiarch 目录），并只收录 resolver 能成功返回的符号：过滤 TLS、地址 0、
  hidden/internal 可见性以及非 `GLOBAL/WEAK/GNU_UNIQUE` binding。
- Mach-O 默认只扫描 resolver auto-open 的 `usr/lib` / `usr/lib/system`；
  需要放宽到 Frameworks 时显式加 `--macos-frameworks`。`.tbd` 只收
  `symbols` / `weak-def-symbols`，跳过 `thread-local-symbols`。
- COFF 同时收录 `_foo@12` 等 32 位修饰名，供 `alt_name()` 回退匹配。
- 生成时按 `assets/symbols/deny-exact.txt` / `deny-prefixes.txt` 剔除
  `__dso_handle` / `_start` / `__libc_start_main`、ELF 版本节点与历史伪符号
  等运行期不可解析的名字。
- 资产格式由 `cargo xtask symbols check` 强制保证：纯 ASCII、严格递增、
  无重复、LF 换行、末尾换行；CI 校验失败会直接阻断合并。
- 解析桩解析失败时不会静默返回：桩内发出真实 trap 指令，跳板对解析结果判空并
  在为空时调用 `llvm.trap`，避免 `jmp` 到 null 或栈残留值。

## 零导入构建（Linux PoC）

`resolve_declare` 只能改写 Rust CGU 的 LLVM IR，因此零导入还需要构建期配合：

1. **`mem*` libcall**：后端会把 `llvm.memcpy` / `llvm.memset` / `llvm.memmove` 和
   `core` 的 `bcmp` / `strlen` 展开成 libc 调用。启用 compiler-builtins 的 `mem`
   特性后，这些符号由本地弱定义提供：
   `-Z build-std-features=compiler-builtins-mem`。

   如果不想修改宿主应用的 build-std，也可以打开
   `[resolve_declare] stub_mem_builtins = true`：Pass 会把当前工具链
   `rust-src` 中的**原生** `compiler_builtins::mem` 源码编译成 LLVM IR，
   作为 hidden weak 定义注入每个 CGU。实测效果与 `compiler-builtins-mem`
   相同（解析桩相关的 `bcmp` / `strlen` / `memcpy` / `memmove` / `memset`
   全部本地化），但要求 nightly 工具链并安装 `rust-src`。
2. **libm 数学内建**：`pow` 来自 `llvm.pow.f64`，默认不会出现在 IR 外部声明中。
   打开 `[resolve_declare] resolve_math_intrinsics = true` 即可。解析桩默认启用
   `lib-unknown-sys` 的 `sys-auto-open`，未命中已加载模块时会在系统库目录中按需
   加载未载入的 `libm`，不再需要仅为 `pow` 保留 `-lm`；下文 `-nostartfiles`
   示例中的 `-lm` 是用于建立 `libm → libc` 依赖链，确保 libc 已载入。
3. **CRT 启动符号**：`__libc_start_main` / `__cxa_finalize` / `__gmon_start__` /
   `_ITM_*` 来自 `crt1.o` / `crti.o` / `crtbegin.o`，不属于任何 Rust CGU。
   使用 `-nostartfiles` 并提供自定义入口与 `__dso_handle`：

```rust
#[unsafe(no_mangle)]
pub static mut __dso_handle: *mut u8 = core::ptr::null_mut();

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start() -> ! {
    core::arch::naked_asm!(
        "xor ebp, ebp",
        "mov edi, dword ptr [rsp]",   // argc
        "lea rsi, [rsp + 8]",         // argv
        "and rsp, -16",
        "call main",                  // rustc 生成的 C main
        "mov edi, eax",
        "mov eax, 60",
        "syscall",
        "ud2",
    )
}
```

配置要点（内置保留表会强制留下 `__cxa_*`，零导入时必须关闭）：

```toml
[rust_toolchain]
toolchain = "nightly"                # 必须与本项目选择的 LLVM 主版本匹配
allocator = "talc"

[resolve_declare]
enabled = true
level = 0
other_pct = 100
enable_builtins = false       # 否则 __cxa_* 会被内置保留表留下
resolve_math_intrinsics = true
```

构建示例：

```bash
RUSTFLAGS="-Z llvm-plugins=/path/to/libalbedollvm.so -C passes=rd \
  -C link-arg=-nostartfiles \
  -C link-arg=-Wl,--no-as-needed -C link-arg=-lm -C link-arg=-Wl,--as-needed" \
OLLVM_CONFIG=/path/to/zero_import.toml \
cargo +nightly build -Z build-std=std,panic_abort,core,alloc \
  -Z build-std-features=compiler-builtins-mem --release
```

在 `tests/passes/resolve_declare/demo_cargo`（严格模式使用
`demo_cargo_nostartfiles`）上实测：`nm -D` 无输出（零未定义动态符号），
demo 的运行期自检正常通过。普通启动流程中 `pow` 由解析桩按需从系统库目录
加载，不需要显式保留 `NEEDED libm.so.6`；`-nostartfiles` 极限模式由于没有
普通 libc 动态引用，加载器可能不建立 libc 映射，而 auto-open 出于安全原因
不会自动加载 libc，因此示例通过 `-lm` 形成 `libm → libc` 依赖链。自动加载会
执行目标系统库的构造器 / `DllMain`；若部署要求严格“不改变模块集合”，应将
解析桩改为 `resolve_now`（当前默认使用 auto-open）。自定义 `_start` 绕过了
libc 启动流程，对依赖
`__environ` / `__libc_start_main` 初始化副作用的 std API 需逐项验证。

## 配置

插件按以下顺序查找配置：

1. 环境变量 `OLLVM_CONFIG` 指向的文件
2. 当前工作目录下的 `ollvm.toml`
3. 都没有时使用内置默认值

示例：

```toml
[rust_toolchain]
toolchain = "stable"                # 必须与 llvm* 特性匹配；stub_mem_builtins 需匹配的 nightly + rust-src
target = "x86_64-unknown-linux-gnu" # 可选，目标三元组：如 x86_64-unknown-linux-gnu / aarch64-apple-darwin
target_dir = "/var/cache/albedollvm" # 必须是绝对路径（POSIX、Windows 盘符或 UNC；别名 build_dir）

[rust_remove_panic]
enabled = true
mode = "trap"
exit_code = 101

[remove_leak]
enabled = true
enable_builtins = true

[[remove_leak.rules]]
name = "InternalSecretKey"
min_len = 24
max_len = 256
substrings = ["sk-live-", "sk-test-"]
regex = '(sk-(?:live|test)-[0-9a-zA-Z]{16,64})'

[[target_func.rules]]
func = "mix64"
path = ["demo"]
pass = ["pass2", "pass3"]  # 对该函数应用这两个pass
exclude = false            # 控制是排除还是启用

[[target_func.rules]]
path = ["lib_unknown", "core"]
# 空pass表示应用全部pass

[[target_func.rules]]
func = "rpp64"
path = ["lib_unknown", "core"]
pass = ["pass3"]
exclude = true             # 在 core 中单独为 rpp64 排除 pass3

# target_func 只维护显式选择 / 排除规则；概率与等级请在对应 Pass 自己的配置段设置。
[slice_obfuscation]
enabled = true
other_pct = 0

[[slice_obfuscation.rules]]
name = "SoE2ESecret"
min_len = 24
max_len = 256
substr = ["sk-live-so-e2e-"]
regex = 'sk-live-so-e2e-[0-9a-f]{16}'
level = 2                  # 0：传统 obfstr；1..=3：obfstr2

[basic_block_split]
enabled = true
prob_pct = 65            # 未命中 target_func 规则的函数参与混淆的概率 (%)
mandatory_blocks = 3     # 概率未命中时仍强制切分最大的前 N 个基本块
max_added_blocks = 30    # 单函数新增块预算 (切分子块 + 垃圾块)
pred_level = "fast"      # fast | medium | heavy | mixed (不透明谓词强度层级)
per_block_skip = true    # true：含 token/musttail/EH 终结符的块单独跳过；false：整函数跳过

[resolve_declare]
enabled = true
level = 1                  # 0：传统 obfstr；1..=3：obfstr2
other_pct = 100            # 未命中 target_func 规则时的默认抽样概率
# enable_builtins = true           # 内置运行时符号保留表（__cxa_* / mem* / dlsym 等）
# stub_mem_builtins = false        # 把工具链原生 compiler_builtins::mem 编译为 IR
                                   # 注入每个 CGU，本地化 bcmp/strlen/mem*
                                   # 需要 nightly + rust-src
# resolve_math_intrinsics = false  # 将 llvm.pow 等数学内建提升为 libm 动态解析
                                   # 解析桩会按需从系统库目录自动加载 libm

# 符号最终还要通过「系统库白名单」闸门（抽样与 target_func 规则之后）：
# 只有 lib-unknown 在系统库目录中能解析到的导出才会被改写为动态解析；
# 仅存在于静态归档、自定义库、TLS 或 Mangled 声明中的符号保持原导入。
# 白名单数据由 cargo xtask symbols fetch 更新到 assets/symbols/*.symbols，
# CI 定时提交，见 .github/workflows/symbols.yml。

# target_func 只维护显式选择 / 排除规则；未命中规则时由 resolve_declare.other_pct / level 决定
[[target_func.rules]]
func = "VirtualProtect"
pass = ["resolve_declare"]
scope = "import"
level = 3

[[target_func.rules]]
func = "malloc"
pass = ["resolve_declare"]
scope = "import"
exclude = true
```

`BasicBlockSplit` 的门控语义：声明函数、EH personality 例程（`rust_eh_personality`）、
空函数与块数超过 `max_total_blocks` 的函数整函数跳过；`per_block_skip = true`（默认）时
其余函数按块过滤——含 token 型指令（catchpad/cleanuppad 等 WinEH funclet）、musttail
调用或 invoke/catchswitch/cleanupret/catchret/resume/indirectbr/callbr 终结符的块不参与
切分，其余块正常切分（PHI 由切分实现保证重连），landingpad 块始终不切分。
`per_block_skip = false` 时恢复整函数门控：函数内任一处命中即整函数跳过，
含 unwind 的 Rust 函数将基本不被覆盖。

## 测试

```bash
cargo test
```

测试按「一个文件 = 一个测试目标 = 一个 `#[test] fn run()`」组织：
`tests/passes/<pass>/test_<layer>_<scenario>.rs`，Cargo 目标名统一为
`<pass>_<layer>_<scenario>`；场景配置就近内联，公共 harness 位于
`tests/common/mod.rs`。

测试分三层维护：

- **IR 级测试**：`tests/passes/<pass>/demo_llvm_ir/` 存放该 Pass 的 `.ll` 样本，
  通过 `opt-<LLVM_VERSION_MAJOR>`（如 `opt-23`）加载插件、运行指定 Pass，检查输出 IR 与日志。
- **Pass 效果验证**：`tests/passes/<pass>/demo_cargo/` 是该 Pass 独立的最小
  Cargo 工程，只放验证该 Pass 效果所必需的代码——`remove_leak` 的敏感字符串擦除、
  `slice_obfuscation` 的运行期解密、`rust_remove_panic` 的 panic 终止、
  `resolve_declare` 的导入表收敛与零导入 `_start`。工程使用与所选 LLVM 版本匹配的
  Rust 工具链（自动探测，可用 `OLLVM_TEST_TOOLCHAIN` 覆盖）+ `-Z build-std` 编译。
- **公共压测样例**：`tests/samples/poj_cargo` 是独立于所有 Pass 的真实负载工程
  （控制流 / PHI、并发与 TLS、原子操作、FFI 与 C++ 桥接、内联汇编、SIMD、
  unwind、正则与压缩、本地 HTTP 服务），每个 Pass 的 Cargo 测试都会用自己的配置
  编译并运行它，全部检查项必须通过。`gate` profile 为 `opt-level = 3` + fat LTO +
  单 CGU + `panic = "unwind"`；依赖 `catch_unwind` 的探测项由默认开启的
  `panic-probes` feature 控制，`rust_remove_panic` 压测时用
  `--no-default-features` 关闭。
- **Linux 零导入测试**（`tests/passes/resolve_declare/test_no_import_allow_crt.rs`、
  `test_no_import_strict_zero.rs`）：
  - `allow_crt`：允许 Pass 触及不到的 CRT 符号，验证其余导入全部消除；
  - `strict_zero`：`-nostartfiles` + `demo_cargo_nostartfiles` 的自定义
    naked `_start`，验证 `nm -D` 未定义动态符号严格为空，用于评估 shellcode /
    极限受限环境。
  这两个用例必须跑在纯 Rust 的最小 demo 上：压测样例链接了 C/C++ 目标文件
  （`zstd-sys`、cxx 桥接），其中的 libc 调用不经过 rustc，Pass 无法触及。

> 项目支持范围为 LLVM 21 ~ 23。`resolve_declare` / `slice_obfuscation` 的测试会调用
> `rs2ir`，其临时工程依赖要求 Rust 1.92+；LLVM 21 ~ 23 都有满足条件的匹配工具链，
> 因此三版均可运行完整测试。`slice_obfuscation` 压测按 `module` 规则混淆样例自身的
> 全部常量数组，避免 `other_pct = 100` 全量抽样在大依赖（如 `gimli`）上触发数分钟的
> 单次 IR 合成。

工具链自动探测优先使用 `OLLVM_TEST_TOOLCHAIN`（会校验 LLVM 主版本）；未设置时通过
`rustup toolchain list` 枚举本机工具链，按 `tests/common/toolchain.rs` 的
LLVM ↔ Rust 规则表（CI 固定版本 → 匹配的 Nightly / 发布版本 → 滚动通道）排序，
再用 `rustc -vV` 实测裁决。匹配 LLVM 但缺少 `rust-src` 时，纯 IR 测试仍可运行；
Cargo 端到端测试会在启动前给出 `rustup component add rust-src` 的安装提示。

常用命令：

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
```


## 项目结构

```text
├── assets
│   └── banner.svg
├── Cargo.lock
├── Cargo.toml
├── CHANGELOG.md
├── LICENSE
├── ollvm.toml
├── README.md
├── src
│   ├── passes
│   │   ├── mod.rs
│   │   ├── remove_leak.rs
│   │   ├── resolve_declare.rs
│   │   ├── rust_remove_panic.rs
│   │   └── slice_obfuscation.rs
│   ├── lib.rs
│   └── utils
│       ├── conf
│       │   ├── remove_leak.rs
│       │   ├── resolve_declare.rs
│       │   ├── rust_remove_panic.rs
│       │   ├── rust_toolchain.rs
│       │   ├── slice_obfuscation.rs
│       │   └── target_func.rs
│       ├── conf.rs
│       ├── ir_utils
│       │   ├── link.rs
│       │   ├── mod.rs
│       │   ├── rewrite
│       │   │   └── mod.rs
│       │   └── rs2ir
│       │       └── mod.rs
│       ├── logger.rs
│       └── mod.rs
└── tests
    ├── common
    │   ├── mod.rs                      # 测试 harness（插件构建、opt / Cargo 构建与运行）
    │   └── toolchain.rs                # LLVM ↔ Rust 规则表与工具链自动探测
    ├── samples
    │   └── poj_cargo                   # 各 Pass 共用的独立压测样例工程
    │       ├── build.rs
    │       ├── Cargo.toml
    │       └── src
    ├── toolchain_rules.rs              # 规则表 / rustup 解析的纯逻辑测试
    └── passes
        ├── remove_leak
        │   ├── demo_cargo              # 敏感字符串擦除效果验证
        │   ├── demo_llvm_ir
        │   ├── test_ir_scrub.rs
        │   ├── test_ir_disabled.rs
        │   ├── test_cargo_e2e.rs
        │   └── test_cargo_stress.rs
        ├── resolve_declare
        │   ├── demo_cargo              # 导入表收敛效果验证（纯 Rust + Tokio）
        │   ├── demo_cargo_nostartfiles # 严格零导入 _start
        │   ├── demo_llvm_ir
        │   ├── support.rs              # 零导入用例共享配置
        │   ├── test_ir_thunk_fallback.rs
        │   ├── test_ir_weak_constexpr.rs
        │   ├── test_ir_math_intrinsic.rs
        │   ├── test_ir_disabled.rs
        │   ├── test_cargo_e2e.rs
        │   ├── test_cargo_stub_mem_builtins.rs
        │   ├── test_no_import_allow_crt.rs
        │   └── test_no_import_strict_zero.rs
        ├── rust_remove_panic
        │   ├── demo_cargo              # panic 终止效果验证
        │   ├── demo_llvm_ir
        │   ├── test_ir_trap.rs
        │   ├── test_ir_exit.rs
        │   ├── test_cargo_e2e.rs
        │   └── test_cargo_stress.rs
        └── slice_obfuscation
            ├── demo_cargo              # 运行期解密效果验证
            ├── demo_llvm_ir
            ├── test_ir_rules_phi.rs
            ├── test_ir_full_sampling.rs
            ├── test_ir_disabled.rs
            ├── test_cargo_e2e.rs
            └── test_cargo_stress.rs
```

## 许可证

本项目采用 [Mozilla Public License 2.0](LICENSE)（MPL-2.0）。

