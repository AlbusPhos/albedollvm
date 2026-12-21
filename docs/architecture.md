# 项目结构

## 模块概览

- `src/lib.rs`：通过 `export_llvm_plugin!` 注册插件，在 `register_module_pipeline_parsing_callback` 中按长名 / 短名挂载 Pass。
- `src/passes/`：10 个 LLVM Pass 的实现（`remove_leak`、`rust_remove_panic`、`slice_obfuscation`、`resolve_declare`、`basic_block_split`、`control_flow_entanglement`、`control_flow_flattening`、`anti_disassembly`、`mixed_boolean_arithmetic`、`affine_encoding`）。
- `src/utils/conf/`：TOML 配置模型与 `CONFIG` 单例（`LazyLock`）；顶层 Pass 配置提供 `Default` 与（需要时）`finalize()`，规则覆盖配置与部分简化结构使用 `derive(Default)` / `serde(default)`，由 `OllvmConfig::load()` 调用已实现的 `finalize()`；`default_rules/` 负责符号白名单懒解压与二分查询。
- `src/utils/ir_utils/`：Pass 共享 IR 基础设施：`affine.rs`（模 `2^n` 仿射编码运算原语）、`cfg.rs`（函数/基本块门控原语）、`entangle.rs`（不透明谓词守卫边、真实块假边支配分析、克隆垃圾块、幽灵状态与运行期 twin/trampoline）、`link.rs`（跨模块链接与 GUID）、`llvm_raw.rs`（raw LLVM 资源 RAII 封装）、`rewrite/`（指令 / 常量 / PHI / EH 改写原语）、`rs2ir/`（临时 Cargo 工程、分配器策略、缓存与 Rust → LLVM IR 编译）、`stubs/`（Pass 专用运行期桩源码模板：混淆/解析/谓词/PRNG helper/反反汇编模板）。
- `build.rs`：构建期校验并 LZ4 压缩 `assets/symbols/*.symbols` 到 `OUT_DIR`，供插件通过 `include_bytes!` 嵌入。
- `tests/`：IR 级、Cargo e2e、Linux / macOS → Windows 交叉编译测试（通过 Wine 运行验证，部分用例做 PE 静态断言）、公共压测样例 `samples/stress_cargo` 与 harness。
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
│   └── passes
│       ├── anti_disassembly
│       │   ├── demo_cargo            # 反反汇编模板注入语义验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_disabled.rs
│       │   ├── test_ir_inject.rs
│       │   ├── test_ir_aarch64.rs
│       │   ├── test_ir_extra_sites.rs
│       │   ├── test_ir_invoke_gate.rs
│       │   ├── test_ir_target_skip.rs
│       │   ├── test_ir_unsupported_arch.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   ├── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       │   └── test_cargo_stress.rs
│       ├── basic_block_split
│       │   ├── demo_cargo            # 基本块切分效果验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_disabled.rs
│       │   ├── test_ir_split.rs
│       │   ├── test_ir_edge_forms.rs
│       │   ├── test_ir_target_skip.rs
│       │   ├── test_ir_max_blocks_skip.rs
│       │   ├── test_ir_budget_split_pct.rs
│       │   ├── test_ir_target_func_budget_split_pct.rs
│       │   ├── test_ir_target_func_max_blocks_skip.rs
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
│       │   ├── test_ir_unsupported.rs
│       │   ├── test_ir_fix_stack_iters.rs
│       │   ├── test_ir_helper_decls.rs
│       │   ├── test_ir_helper_partial.rs
│       │   ├── test_ir_switch_zero.rs
│       │   ├── test_ir_post_opt.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   ├── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       │   └── test_cargo_stress.rs
│       ├── affine_encoding
│       │   ├── demo_cargo            # 仿射编码语义验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_affine.rs
│       │   ├── test_ir_disabled.rs
│       │   ├── test_ir_target_skip.rs
│       │   ├── test_ir_max_insts.rs
│       │   ├── test_ir_flags.rs
│       │   ├── test_ir_rewrite_budget.rs
│       │   ├── test_ir_target_func_max_insts.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_stress.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   └── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       ├── mixed_boolean_arithmetic
│       │   ├── demo_cargo            # 纯 MBA 语义验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_mba.rs
│       │   ├── test_ir_disabled.rs
│       │   ├── test_ir_target_skip.rs
│       │   ├── test_ir_max_insts.rs
│       │   ├── test_ir_max_replaced_insts.rs
│       │   ├── test_ir_freezes_undef.rs
│       │   ├── test_ir_flag_refinement.rs
│       │   ├── test_ir_flag_refinement_disabled.rs
│       │   ├── test_ir_simd.rs
│       │   ├── test_ir_simd_disabled.rs
│       │   ├── test_ir_simd_gated.rs
│       │   ├── test_ir_target_func_max_insts.rs
│       │   ├── test_ir_target_func_min_bitwidth.rs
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
│       ├── control_flow_entanglement
│       │   ├── demo_cargo            # 边纠缠语义验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_disabled.rs
│       │   ├── test_ir_entangle.rs
│       │   ├── test_ir_phi_target.rs
│       │   ├── test_ir_side_effects.rs
│       │   ├── test_ir_real_block_pct.rs
│       │   ├── test_ir_predicates_survive_optimize.rs
│       │   ├── test_ir_target_skip.rs
│       │   ├── test_ir_max_blocks_skip.rs
│       │   ├── test_ir_topology.rs
│       │   ├── test_ir_real_target_phi.rs
│       │   ├── test_ir_gating.rs
│       │   ├── test_ir_cond_br_pct_independent.rs
│       │   ├── test_ir_cond_br.rs
│       │   ├── test_ir_switch.rs
│       │   ├── test_ir_invoke.rs
│       │   ├── test_ir_twin.rs
│       │   ├── test_ir_self_loop_fake_target.rs
│       │   ├── test_ir_landingpad_phi.rs
│       │   ├── test_ir_invoke_result_dominance.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_stress.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   └── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       ├── resolve_declare
│       │   ├── demo_cargo            # 导入表收敛效果验证（纯 Rust + Tokio）
│       │   ├── demo_cargo_nostartfiles # 严格零导入 _start
│       │   ├── demo_llvm_ir
│       │   ├── support.rs            # 零导入用例共享配置
│       │   ├── test_ir_failure_policy.rs
│       │   ├── test_ir_thunk_fallback.rs
│       │   ├── test_ir_weak_constexpr.rs
│       │   ├── test_ir_math_intrinsic.rs
│       │   ├── test_ir_disabled.rs
│       │   ├── test_cargo_e2e.rs
│       │   ├── test_cargo_cross_linux_x86_64-pc-windows-gnu.rs
│       │   ├── test_cargo_cross_macos_x86_64-pc-windows-gnu.rs
│       │   ├── test_cargo_stress.rs
│       │   ├── test_cargo_stub_mem_builtins.rs
│       │   ├── test_no_import_allow_crt.rs
│       │   └── test_no_import_strict_zero.rs
│       ├── rust_remove_panic
│       │   ├── demo_cargo            # panic 终止效果验证
│       │   ├── demo_llvm_ir
│       │   ├── test_ir_trap.rs
│       │   ├── test_ir_exit.rs
│       │   ├── test_ir_indirect_only.rs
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
