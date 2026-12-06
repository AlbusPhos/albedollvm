# Changelog

本文件记录本项目所有值得关注的变更。

格式基于 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，
版本号遵循 [语义化版本 2.0.0](https://semver.org/lang/zh-CN/)。

> **版本号说明（0.x 阶段）**：在 1.0.0 发布之前，次版本号（`0.MINOR.0`）的变更
> 也可能包含破坏性改动，请留意标注为 **[BREAKING]** 的条目。

---

## [Unreleased]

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

[Unreleased]: https://github.com/AlbusPhos/albedollvm/compare/v0.1.1-rc2...HEAD
[0.1.1-rc2]: https://github.com/AlbusPhos/albedollvm/compare/v0.1.1-rc1...v0.1.1-rc2
[0.1.1-rc1]: https://github.com/AlbusPhos/albedollvm/compare/b8f54ae0c3b4c7c13a7ca7f3472062d72522da0a...v0.1.1-rc1
[0.1.0]: https://github.com/AlbusPhos/albedollvm/commit/b8f54ae0c3b4c7c13a7ca7f3472062d72522da0a
