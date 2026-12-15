# 测试体系

测试按“一个文件 = 一个测试目标 = 一个 `#[test] fn run()`”组织：

```text
tests/passes/<pass>/test_<layer>_<scenario>.rs
```

Cargo 目标名统一为 `<pass>_<layer>_<scenario>`；场景配置就近内联，公共 harness 位于 `tests/common/mod.rs`。规范性要求（测试命名、必选文件、`[[test]]` 注册、日志契约等）见 [CONTRIBUTING.md](../CONTRIBUTING.md)。

## 三层测试

| 测试层 | 存放位置 | 核心职责 | 触发时机 |
|---|---|---|---|
| IR 级 | `tests/passes/<pass>/demo_llvm_ir/` + `test_ir_*.rs` | 验证 IR 变换形态、跳过条件、配置开关；通过 `opt-<LLVM_VERSION_MAJOR>`（如 `opt-23`）加载插件运行指定 Pass | 每次改动 IR 生成或改写逻辑 |
| Cargo 效果 | `demo_cargo/` + `test_cargo_e2e.rs` | 验证编译期与运行期可见效果（字符串擦除、运行期解密、panic 终止、导入表收敛、零导入等） | 每次改动用户可见功能 |
| 语义压测 | `tests/samples/poj_cargo` + `test_cargo_stress.rs` | 验证**不破坏程序语义**：控制流与 PHI、并发与 TLS、原子操作、FFI 与 C++ 桥接、内联汇编、SIMD、unwind、正则与压缩、本地 HTTP 服务 | 每次改动 Pass 本体或共享 `ir_utils` |

- `demo_cargo` 是各 Pass 独立的最小 Cargo 工程，使用与所选 LLVM 版本匹配的 Rust 工具链（自动探测，可用 `OLLVM_TEST_TOOLCHAIN` 覆盖）+ `-Z build-std` 编译。
- `poj_cargo` 是独立于所有 Pass 的真实负载工程，使用 `gate` profile：`opt-level = 3` + fat LTO + 单 CGU + `panic = "unwind"`。
- `poj_cargo` 默认开启 `panic-probes` feature（含依赖 `catch_unwind` 的探测项）；会剥离 panic 机制的 Pass（如 `rust_remove_panic`）压测时需用 `--no-default-features` 关闭。

## Linux 零导入测试

`tests/passes/resolve_declare/test_no_import_allow_crt.rs` 与 `test_no_import_strict_zero.rs`：

- `allow_crt`：允许 Pass 触及不到的 CRT 符号，验证其余导入全部消除；
- `strict_zero`：`-nostartfiles` + `demo_cargo_nostartfiles` 的自定义 naked `_start`，验证 `nm -D` 未定义动态符号严格为空，用于评估 shellcode / 极限受限环境。

这两个用例必须跑在纯 Rust 的最小 demo 上：压测样例链接了 C/C++ 目标文件（`zstd-sys`、cxx 桥接），其中的 libc 调用不经过 rustc，Pass 无法触及。

## 工具链自动探测与 LLVM 版本

> 项目支持范围为 LLVM 21 ~ 23。`resolve_declare` / `slice_obfuscation` 的测试会调用 `rs2ir`，其临时工程依赖要求 Rust 1.92+；LLVM 21 ~ 23 都有满足条件的匹配工具链，因此三版均可运行完整测试。`slice_obfuscation` 压测按 `module` 规则混淆样例自身的全部常量数组，避免 `other_pct = 100` 全量抽样在大依赖（如 `gimli`）上触发数分钟的单次 IR 合成。

工具链自动探测优先使用 `OLLVM_TEST_TOOLCHAIN`（会校验 LLVM 主版本）；未设置时通过 `rustup toolchain list` 枚举本机工具链，按 `tests/common/toolchain.rs` 的 LLVM ↔ Rust 规则表排序，再用 `rustc -vV` 实测裁决。匹配 LLVM 但缺少 `rust-src` 时，纯 IR 测试仍可运行；Cargo 端到端测试会在启动前给出 `rustup component add rust-src` 的安装提示。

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
```

本地完整验证层级（L0~L3）、CI 矩阵与平台限制见 [CONTRIBUTING.md](../CONTRIBUTING.md) 与 [building.md](building.md)。
