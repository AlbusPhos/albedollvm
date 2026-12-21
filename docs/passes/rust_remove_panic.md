# RustRemovePanic (`rp`)

移除 Rust panic 函数体与直接调用点，使 panic 路径统一转为进程终止或陷阱指令。

## 配置

```toml
[rust_remove_panic]
enabled = true
mode = "exit"     # trap | exit
exit_code = 101
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `mode` | `"trap"` / `"exit"` | `"exit"` | `trap` 生成 `@llvm.trap()`（x86 为 `ud2`，ARM64 为 `brk`）；`exit` 生成 `@exit(i32)` |
| `exit_code` | `i32` | `101` | 仅 `exit` 模式使用的退出码 |

## 行为

- 通过 demangle 后的名称识别 panic 相关函数，模式覆盖 `core::panicking`、`::panic_fmt`、`panic_bounds_check` / `panic_display` / `panic_const` / `panic_nounwind`、`rust_begin_unwind`、`__rust_start_panic`、`rust_panic_with_hook`、`::begin_panic`、`unwrap_failed` / `expect_failed` / `assert_failed` 等。
- 对已定义的 panic 相关函数：清空原函数体，重建入口块并插入终止调用 + `unreachable`，函数本体标记 `noreturn`，同时清理 comdat、设为 `dso_local` 并改为内部链接/默认可见性；`exit` / `llvm.trap` 声明标注 `noreturn` / `nounwind` / `cold`，插入的终止调用标注 `noreturn`。
- 对直接调用点（`call` / `invoke` / `callbr`）：在原指令前插入终止调用，并把原指令改为 `unreachable`；保留原有 operand bundle，终止调用统一使用被调函数的调用约定（C）。
- 未命中任何目标或无需改写时保持 IR 不变；有改写时输出统计日志并返回 `PreservedAnalyses::None`。
- 插件注册时在该 Pass 后还会追加 LLVM 的 `adce` 与 `globaldce` 清理死代码。

## 限制与注意

- 该 Pass 不接入 `target_func` 规则引擎；`ModulePass::name()` 与日志标签使用 `RustRemovePanic`。
- 只对**已定义**的 panic 相关函数清空函数体；对仅存在于本模块的外部声明（例如由标准库或上游 crate 提供的真实 panic 实现），不会也无法清空其函数体，只替换本模块中的直接调用点。间接调用（函数指针、全局常量别名等）不在调用点替换范围内：若目标为已定义函数，间接调用会进入被清空的函数体并按配置终止；若目标仅为外部声明，则仍会进入真实的 panic 实现。
- 依赖 `catch_unwind` 的测试（`stress_cargo` 的 `panic-probes` feature）与本 Pass 语义冲突，压测时需使用 `--no-default-features` 关闭。
- `exit` 模式会引入对 C 标准库 `exit` 的调用；零导入场景应选择 `trap` 模式。
