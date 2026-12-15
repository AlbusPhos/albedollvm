# ResolveDeclare (`rd`)

将外部函数 / 全局数据导入改写为零导入的动态符号解析桩：在运行期通过 `lib-unknown` 按名称解析系统库符号，不再依赖静态导入表。支持 PHI、`ConstantExpr`、`__imp_*` 导入槽与 EH funclet。

## 配置

```toml
[resolve_declare]
enabled = true
other_level = 1
other_pct = 100
stub_mem_builtins = false
resolve_math_intrinsics = false
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `other_level` | `u8` | `0` | 未命中 `target_func` 规则时的默认混淆等级：`0` = `obfstr`，`1..=3` = `obfstr2`，越界截断 |
| `other_pct` | `u8` | `100` | 未命中 `target_func` 规则时的默认抽样概率，越界截断至 `100` |
| `stub_mem_builtins` | `bool` | `false` | 将工具链 `rust-src` 中的 `compiler_builtins::mem` 编译为 LLVM IR，作为 hidden weak 定义注入每个 CGU（Windows 暂不启用）；需要 nightly + `rust-src` |
| `resolve_math_intrinsics` | `bool` | `false` | 将 `llvm.pow` 等数学内建提升为普通 `libm` 动态解析导入 |

> 当前配置模型中没有 `[resolve_declare] enable_builtins` 字段（历史文档中的该键会被 TOML 解析器忽略）。符号选择完全由 `target_func` 规则、抽样与系统库白名单共同决定。

## 符号选择顺序

1. 跳过空名、`llvm.*` / `_llvm_*` / `__llvm_*` 内部符号，以及延迟加载槽（`__imp_load_*` 等）。
2. **系统库白名单入口闸门**：动态符号名必须位于目标平台（ELF / Mach-O / COFF）白名单中；32 位 COFF 允许用 `alt_name()`（如 `_foo@12`）回退匹配。未命中白名单的声明保持原导入，并计入拦截统计。该闸门在 `target_func` 规则与 `other_pct` 抽样之前执行，避免对大量非白名单 mangled 声明触发全模块 SlotTracker。
3. 以规则键 `resolve_declare` 查询 `target_func`（日志展示使用 `PASS_NAME = "ResolveDeclare"`）：
   - 命中 `exclude = true` 规则 → 跳过；
   - 命中启用规则 → 使用 `passes.resolve_declare.level`（未指定则回退 Pass 的 `other_level`）；可写内联表 `passes = { resolve_declare = { level = 3 } }`，也可在对应 `[[target_func.rules]]` 后写子表 `[target_func.rules.passes.resolve_declare]` + `level = 3`；
   - 命中仅指定给其他 Pass 的规则 → 本 Pass 跳过；
   - 未命中任何规则（`Abstain`）→ 按 `other_pct` 抽样，未抽中则跳过。
4. 形态过滤：跳过 `dso_local` 外部声明，以及 `hidden` / `protected` 可见性声明。
5. 计算最终等级 `effective_level(rule_level)`，并截断到 `0..=3`。

因此仅存在于静态归档、自定义库、TLS 或 Mangled 声明中的符号不会被改写。注意：如果 `ZSTD_*`、`BZ2_*`、`sqlite3_*` 等库已作为系统共享库安装且 resolver 能解析到，它们也会在白名单中并被放行。

## 改写方式与失败处理

- 非变参强符号函数且无 Comdat / section / 受限属性时，优先原地改写为 `define internal` 跳板：调用点无需改动。解析桩返回空指针时，跳板会先判空并调用 `llvm.trap`，避免跳转到 null 或栈残留值。
- 无法走跳板的目标（全局变量、变参 / 弱符号等）走指令级替换路径：在首个非 PHI 位置插入解析调用并替换引用；解析失败时桩内同样发出 trap。
- 改写过程中会剥离可处理的 `ConstantExpr`、处理 PHI 与 EH funclet；仍残留常量级 / 元数据级静态引用的声明会保留，避免非法 IR 或 ThinLTO 崩溃。
- 完成后输出统计日志：原地跳板数、指令级重写引用数、彻底移除的声明数、保留的常量级引用声明数。

## 系统库白名单与零导入

- 白名单按平台保存在 `assets/symbols/elf.symbols` / `macho.symbols` / `coff.symbols`，由 `build.rs` 在构建期用 LZ4 压缩嵌入，首次查询懒解压，检索使用零分配字节行二分查找。
- 白名单机制与资产维护（禁止手改、`cargo xtask symbols check/fetch`）见 [assets/symbols/README.md](../../assets/symbols/README.md)。
- 构建期配合（`mem*` 本地化、libm 解析、CRT 启动符号与自定义 `_start`）见 [zero-import.md](../zero-import.md)。
- 该 Pass 只能改写 Rust CGU 的 LLVM IR；链接进来的 C / C++ 目标文件中的外部调用不在处理范围内。
- 默认解析桩启用 `lib-unknown-sys` 的 `sys-auto-open`，会按需从系统库目录加载未载入模块（如 `libm`）；自动加载会执行目标库构造器 / `DllMain`，对“不改变模块集合”有严格要求时需评估该行为。
