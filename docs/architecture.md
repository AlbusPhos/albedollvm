# 项目结构

## 模块概览

- `src/lib.rs`：通过 `export_llvm_plugin!` 注册插件，在 `register_module_pipeline_parsing_callback` 中按长名 / 短名挂载 Pass。
- `src/passes/`：10 个 LLVM Pass 的实现（`remove_leak`、`rust_remove_panic`、`slice_obfuscation`、`resolve_declare`、`basic_block_split`、`control_flow_entanglement`、`control_flow_flattening`、`anti_disassembly`、`mixed_boolean_arithmetic`、`affine_encoding`）。
- `src/utils/conf/`：TOML 配置模型与 `CONFIG` 单例（`LazyLock`）；顶层 Pass 配置提供 `Default` 与（需要时）`finalize()`，规则覆盖配置与部分简化结构使用 `derive(Default)` / `serde(default)`，由 `OllvmConfig::load()` 调用已实现的 `finalize()`；`default_rules/` 负责符号白名单懒解压与二分查询。
- `src/utils/ir_utils/`：Pass 共享 IR 基础设施：`affine.rs`（模 `2^n` 仿射编码运算原语）、`cfg.rs`（函数/基本块门控原语）、`entangle.rs`（不透明谓词守卫边、真实块假边支配分析、克隆垃圾块、幽灵状态与运行期 twin/trampoline）、`link.rs`（跨模块链接与 GUID）、`llvm_raw.rs`（raw LLVM 资源 RAII 封装）、`rewrite/`（指令 / 常量 / PHI / EH 改写原语）、`rs2ir/`（临时 Cargo 工程、分配器策略、缓存与 Rust → LLVM IR 编译）、`stubs/`（Pass 专用运行期桩源码模板：混淆/解析/谓词/PRNG helper/反反汇编模板）。
- `build.rs`：构建期校验并 LZ4 压缩 `assets/symbols/*.symbols` 到 `OUT_DIR`，供插件通过 `include_bytes!` 嵌入。
- `tests/`：IR 级、Cargo e2e、Linux / macOS → Windows 交叉编译测试（通过 Wine 运行验证，部分用例做 PE 静态断言）、WSL2 交叉运行测试（Linux 宿主加载插件，Windows GNU 产物在真实 Windows 上运行）、公共压测样例 `samples/stress_cargo` 与 harness。
- `xtask/`：符号白名单抓取 / 校验与 CI 定向测试规划工具。

Pass 运行期处理流程：

```text
rustc -Z llvm-plugins=... -C passes=<pass>
  → src/lib.rs 注册回调
  → 对应 Pass（读取 utils/conf 的 CONFIG）
  → 复用 utils/ir_utils 改写 IR / 生成运行期桩
  → 返回 PreservedAnalyses
```

## 目录树

```text
├── assets
│   ├── banner.svg
│   ├── passes
│   │   └── anti_disassembly
│   │       ├── entry-gadget.png
│   │       └── ida-disassembly.png
│   └── symbols                       # resolve_declare 白名单资产（由 xtask 生成与校验）
│       ├── elf.symbols / macho.symbols / coff.symbols
│       ├── deny-exact.txt / deny-prefixes.txt
│       └── README.md
├── build.rs                          # 校验并压缩符号资产到 OUT_DIR
├── Cargo.lock
├── Cargo.toml
├── CHANGELOG.md
├── CONTRIBUTING.md
├── LICENSE
├── ollvm.toml
├── README.md
├── docs
│   ├── architecture.md               # 本文件
│   ├── building.md                   # LLVM 版本、构建与 CI
│   ├── configuration.md              # 配置查找顺序与全局配置语义
│   ├── cross-compile-windows.md       # 用户工程交叉编译到 Windows 的步骤与限制
│   ├── roadmap.md                    # 版本规划
│   ├── sponsorship.md                # 赞助说明
│   ├── testing.md                    # 测试体系与常用命令
│   ├── zero-import.md                # Linux 零导入 PoC
│   └── passes                        # 各 Pass 行为与配置
├── src
│   ├── passes
│   │   ├── mod.rs
│   │   ├── affine_encoding.rs
│   │   ├── anti_disassembly.rs
│   │   ├── basic_block_split.rs
│   │   ├── control_flow_entanglement.rs
│   │   ├── control_flow_flattening.rs
│   │   ├── mixed_boolean_arithmetic.rs
│   │   ├── remove_leak.rs
│   │   ├── resolve_declare.rs
│   │   ├── rust_remove_panic.rs
│   │   └── slice_obfuscation.rs
│   ├── lib.rs
│   └── utils
│       ├── conf
│       │   ├── default_rules        # 白名单懒解压与二分查询
│       │   ├── affine_encoding.rs
│       │   ├── anti_disassembly.rs
│       │   ├── basic_block_split.rs
│       │   ├── control_flow_entanglement.rs
│       │   ├── control_flow_flattening.rs
│       │   ├── mixed_boolean_arithmetic.rs
│       │   ├── remove_leak.rs
│       │   ├── resolve_declare.rs
│       │   ├── rust_remove_panic.rs
│       │   ├── rust_toolchain.rs
│       │   ├── slice_obfuscation.rs
│       │   └── target_func.rs
│       ├── conf.rs
│       ├── ir_utils
│       │   ├── affine.rs
│       │   ├── cfg.rs
│       │   ├── entangle.rs
│       │   ├── link.rs
│       │   ├── llvm_raw.rs
│       │   ├── mod.rs
│       │   ├── rewrite
│       │   │   ├── const_expr.rs
│       │   │   ├── funclet.rs
│       │   │   ├── mod.rs
│       │   │   ├── operand.rs
│       │   │   ├── phi.rs
│       │   │   └── use_list.rs
│       │   ├── rs2ir
│       │   │   ├── allocator.rs
│       │   │   ├── build.rs
│       │   │   ├── cache.rs
│       │   │   ├── mem_builtins.rs
│       │   │   ├── mod.rs
│       │   │   └── project.rs
│       │   └── stubs
│       │       ├── anti_disassembly.rs
│       │       ├── cff.rs
│       │       ├── literal.rs
│       │       ├── mod.rs
│       │       ├── obf_slice.rs
│       │       ├── predicates.rs
│       │       └── sym_resolve.rs
│       ├── logger.rs
│       └── mod.rs
├── tests
│   ├── common
│   │   ├── mod.rs                    # 测试 harness（插件构建、opt / Cargo 构建与运行）
│   │   └── toolchain.rs              # LLVM ↔ Rust 规则表与工具链自动探测
│   ├── samples
│   │   └── stress_cargo              # 各 Pass 共用的独立压测样例工程
│   │       ├── build.rs
│   │       ├── Cargo.lock
│   │       ├── Cargo.toml
│   │       └── src
│   ├── toolchain_rules.rs            # 规则表 / rustup 解析的纯逻辑测试
│   └── passes                        # 各 Pass 独立测试目录：demo_llvm_ir / demo_cargo 夹具与 IR / Cargo e2e / stress / 交叉编译用例
│       ├── affine_encoding           # 仿射编码：IR 形态 / 标志 / 预算、Cargo e2e、压测、交叉编译
│       ├── anti_disassembly          # 反反汇编模板注入：IR 门控 / 多架构、Cargo e2e、压测、交叉编译
│       ├── basic_block_split         # 基本块切分：IR 切分 / 预算 / 跳过门控、Cargo e2e、压测、交叉编译
│       ├── control_flow_entanglement # 边纠缠：IR 守卫 / 真实块 / 双胞胎 / EH 门控、Cargo e2e、压测、交叉编译
│       ├── control_flow_flattening   # 平坦化：IR 状态机 / PRNG helper / 门控、Cargo e2e、压测、交叉编译
│       ├── mixed_boolean_arithmetic  # 纯 MBA：IR 标量 / 向量 / 标志 / freeze / 预算、Cargo e2e、压测、交叉编译
│       ├── remove_leak               # 字符串擦除：IR 规则 / 非 i8 / NUL / 长度语义、Cargo e2e、压测、交叉编译
│       ├── resolve_declare           # 零导入：IR 解析桩 / 失败策略 / 数学内建、Cargo e2e、零导入（allow_crt / strict_zero）、stub_mem_builtins、压测、交叉编译、support.rs
│       ├── rust_remove_panic         # panic 移除：IR trap / exit / 调用约定 / 仅间接引用、Cargo e2e、压测、交叉编译
│       └── slice_obfuscation         # 常量数组混淆：IR 规则 / PHI / i128 / ConstantExpr / 栈安全、Cargo e2e、压测、交叉编译
└── xtask
    ├── Cargo.toml
    └── src
        ├── ci.rs                     # CI 定向测试规划
        ├── main.rs
        └── symbols                   # 符号白名单抓取、剔除与校验
            ├── check.rs
            ├── elf.rs
            ├── macho.rs
            ├── pe.rs
            ├── mod.rs
            └── util.rs
```
