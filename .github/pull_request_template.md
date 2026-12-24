<!--
PR 自检清单。勾选即可，未覆盖项请写明原因。
细节见 CONTRIBUTING.md：2.1 新增 Pass 落点与文档同步 / 2.2 测试目录与规则 / 3 测试与日志契约 / 4.4 日志与注释。
-->

## 改动概述

<!-- 动机、影响范围（涉及哪些 Pass / 配置段 / 资产）、是否相对最近已发布版本 BREAKING -->

## 验证

<!-- 勾选实际执行过的层级，并保留执行过的命令 -->

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo deny check`（依赖或 `deny.toml` 变更时）
- [ ] `cargo xtask symbols check`
- [ ] `cargo test -p xtask --locked`
- [ ] `cargo clippy -p xtask --all-targets --locked -- -D warnings`
- [ ] `cargo check --all-targets --no-default-features --features llvm<XX> --locked`
- [ ] `cargo clippy --all-targets --no-default-features --features llvm<XX> --locked -- -D warnings`
- [ ] `cargo test --test <pass>_<layer>_<scenario>`（列出跑过的目标）
- [ ] 全量 `cargo test`（LLVM 版本 / 工具链：______）
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --no-default-features --features llvm23 --locked`（改动公开文档注释时）

## 测试覆盖

- [ ] IR 级：`tests/passes/<pass>/test_ir_*.rs`
- [ ] Cargo 效果：`tests/passes/<pass>/test_cargo_e2e.rs`
- [ ] 压测：`tests/passes/<pass>/test_cargo_stress.rs`（`stress_cargo` gate profile）
- [ ] 新增测试文件已在 `Cargo.toml` 注册 `[[test]]`
- [ ] 每个测试文件只有一个 `#[test] fn run()`

未覆盖项说明：

## 文档同步

- [ ] CHANGELOG `[Unreleased]` 已按最终态整合（分类：Added / Changed / Fixed / Security；未发布新功能的中间迭代已合并）
- [ ] 仅相对最近已发布版本的破坏性变更标注 **BREAKING**
- [ ] README（Pass 一览 / 快速开始）与对应 `docs/` 页面（`passes/` / `configuration.md` / `architecture.md` / `building.md` 等）
- [ ] `ollvm.toml` 示例配置
- [ ] `docs/`、`README.md` 与 `ollvm.toml` 仅描述当前最终态，无未发布中间态的幽灵说明
- [ ] `assets/symbols/README.md`（资产流程变化时）

## 其他

- [ ] 新增 / 修改 `.rs` 文件带 MPL-2.0 SPDX 文件头及空行后的仓库相对路径注释
- [ ] 新增 `unsafe` 已注释不变量依据
- [ ] 新增 / 修改的 `//`、`//!`、`///` 注释精简且关键（无复述代码、无过程叙述、无长段背景）
- [ ] 未引入新的调试用环境变量开关（临时调试开关不得遗留；如有则已清理或收敛为 `ollvm.toml` 配置）
- [ ] 未提交真实密钥 / 私有符号（测试夹具只用假数据）
