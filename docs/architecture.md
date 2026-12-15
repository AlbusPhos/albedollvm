# 项目结构

## 模块概览

- `src/lib.rs`：通过 `export_llvm_plugin!` 注册插件，在 `register_module_pipeline_parsing_callback` 中按长名 / 短名挂载 Pass。
- `src/passes/`：8 个 LLVM Pass 的实现（`remove_leak`、`rust_remove_panic`、`slice_obfuscation`、`resolve_declare`、`basic_block_split`、`control_flow_flattening`、`anti_disassembly`、`instruction_substitute`）。
- `src/utils/conf/`：TOML 配置模型与 `CONFIG` 单例（`LazyLock`）；各模块提供手写 `Default` 与 `finalize()`；`default_rules/` 负责符号白名单懒解压与二分查询。
- `src/utils/ir_utils/`：Pass 共享 IR 基础设施：`link.rs`（跨模块链接与 GUID）、`llvm_raw.rs`（raw LLVM 资源 RAII 封装）、`rewrite/`（指令 / 常量 / PHI / EH 改写原语）、`rs2ir/`（临时 Cargo 工程、分配器策略、缓存与 Rust → LLVM IR 编译）、`stubs/`（Pass 专用运行期桩源码模板：混淆/解析/谓词/PRNG helper）。
- `build.rs`：构建期校验并 LZ4 压缩 `assets/symbols/*.symbols` 到 `OUT_DIR`，供插件通过 `include_bytes!` 嵌入。
- `tests/`：IR 级、Cargo e2e、Linux / macOS → Windows 交叉编译测试（均通过 Wine 运行并做 PE 静态校验）、公共压测样例 `samples/poj_cargo` 与 harness。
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
│   ├── testing.md                    # 测试体系与常用命令
│   ├── zero-import.md                # Linux 零导入 PoC
│   └── passes                        # 各 Pass 行为与配置
├── src
│   ├── passes
│   │   ├── mod.rs
│   │   ├── anti_disassembly.rs
│   │   ├── basic_block_split.rs
│   │   ├── control_flow_flattening.rs
│   │   ├── instruction_substitute.rs
│   │   ├── remove_leak.rs
│   │   ├── resolve_declare.rs
│   │   ├── rust_remove_panic.rs
│   │   └── slice_obfuscation.rs
│   ├── lib.rs
│   └── utils
│       ├── conf
│       │   ├── default_rules        # 白名单懒解压与二分查询
│       │   ├── anti_disassembly.rs
│       │   ├── basic_block_split.rs
│       │   ├── control_flow_flattening.rs
│       │   ├── instruction_substitute.rs
│       │   ├── remove_leak.rs
│       │   ├── resolve_declare.rs
│       │   ├── rust_remove_panic.rs
│       │   ├── rust_toolchain.rs
│       │   ├── slice_obfuscation.rs
│       │   └── target_func.rs
│       ├── conf.rs
│       ├── ir_utils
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
│   │   └── poj_cargo                 # 各 Pass 共用的独立压测样例工程
│   │       ├── build.rs
│   │       ├── Cargo.toml
│   │       └── src
│   ├── toolchain_rules.rs            # 规则表 / rustup 解析的纯逻辑测试
│   └── passes
│       ├── anti_disassembly
│       ├── basic_block_split
│       │   ├── demo_cargo            # 基本块切分效果验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_disabled.rs
│       │   ├── test_ir_split.rs
│       │   ├── test_ir_edge_forms.rs
│       │   ├── test_ir_target_skip.rs
│       │   ├── test_ir_max_blocks_skip.rs
│       │   ├── test_ir_predicates_survive_optimize.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   ├── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       │   └── test_cargo_stress.rs
│       ├── control_flow_flattening
│       │   ├── demo_cargo            # 递归/并发语义验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_disabled.rs
│       │   ├── test_ir_flatten.rs
│       │   ├── test_ir_splitmix64.rs
│       │   ├── test_ir_cwg.rs
│       │   ├── test_ir_gating.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   ├── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       │   └── test_cargo_stress.rs
│       ├── instruction_substitute
│       │   ├── demo_cargo            # MBA/常量分裂语义验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_substitute.rs
│       │   ├── test_ir_disabled.rs
│       │   ├── test_ir_target_skip.rs
│       │   ├── test_ir_edge_forms.rs
│       │   ├── test_ir_max_insts.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_stress.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   └── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       ├── remove_leak
│       │   ├── demo_cargo            # 敏感字符串擦除效果验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_scrub.rs
│       │   ├── test_ir_disabled.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   ├── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       │   └── test_cargo_stress.rs
│       ├── resolve_declare
│       │   ├── demo_cargo            # 导入表收敛效果验证（纯 Rust + Tokio）
│       │   ├── demo_cargo_nostartfiles # 严格零导入 _start
│       │   ├── demo_llvm_ir
│       │   ├── support.rs            # 零导入用例共享配置
│       │   ├── test_ir_thunk_fallback.rs
│       │   ├── test_ir_weak_constexpr.rs
│       │   ├── test_ir_math_intrinsic.rs
│       │   ├── test_ir_disabled.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   ├── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       │   ├── test_cargo_stub_mem_builtins.rs
│       │   ├── test_no_import_allow_crt.rs
│       │   └── test_no_import_strict_zero.rs
│       ├── rust_remove_panic
│       │   ├── demo_cargo            # panic 终止效果验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_trap.rs
│       │   ├── test_ir_exit.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   ├── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       │   └── test_cargo_stress.rs
│       └── slice_obfuscation
│           ├── demo_cargo            # 运行期解密效果验证
│           ├── demo_llvm_ir
│           ├── test_ir_rules_phi.rs
│           ├── test_ir_full_sampling.rs
│           ├── test_ir_disabled.rs
│           ├── test_cargo_e2e.rs
│           ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│           ├── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│           └── test_cargo_stress.rs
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
