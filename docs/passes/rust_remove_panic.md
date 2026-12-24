# RustRemovePanic (`rp`)

移除 Rust panic 函数体与直接调用点，使 panic 路径统一转为进程终止或陷阱指令。

## 配置

```toml
[rust_remove_panic]
enabled = true
mode = "exit"          # trap | exit
exit_code = 101
redirect_indirect = false
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `mode` | `"trap"` / `"exit"` | `"exit"` | `trap` 生成 `@llvm.trap()`（x86 为 `ud2`，ARM64 为 `brk`）；`exit` 生成 `@exit(i32)` |
| `exit_code` | `i32` | `101` | 仅 `exit` 模式使用的退出码；`finalize()` 对超出 `0..=255` 的值输出告警并截断到该范围（规则级覆盖同样处理） |
| `redirect_indirect` | `bool` | `false` | 把仍需保留的 panic 外部声明的间接引用（非直接调用点的指令使用、全局初始化器）重定向到内部终止桩 |

## 行为

- 通过 demangle（去掉 hash 尾缀）后的完整路径识别 panic 相关函数，且要求首段命名空间为 `core` / `std` / `alloc` / `panic_abort` / `panic_unwind` / `__rustc`：用户 crate 中同名的 `unwrap_failed`、`panic_fmt` 等函数不会被误伤。入口模式覆盖 `begin_panic*` / `rust_panic*`、`panic` / `panic_*` 叶子（不匹配 `panicking`，例如 `std::thread::panicking`；不含 `panic_count`）、`rust_begin_unwind`、`__rust_start_panic`、`rust_panic_with_hook`、`rust_oom`、`alloc_error_handler` / `handle_alloc_error` / `__rust_alloc_error_handler`、`slice_error_fail` / `slice_start_index_len_fail` / `slice_end_index_len_fail`、`unwrap_failed` / `expect_failed` / `assert_failed*` 等；前置快速过滤包含 `_fail` 叶子确保 `slice*_fail` 进入完整匹配。没有 `::` 的 no_mangle 符号若命中叶子表（如 `__rust_alloc_error_handler`）也视为入口。
- 对已定义的 panic 相关函数：清空原函数体，重建入口块并插入终止调用 + `unreachable`，函数本体标记 `noreturn`，同时清理 comdat、设为 `dso_local` 并改为内部链接/默认可见性。`naked` 函数不能插入普通调用，整体跳过并记录日志。
- 终止声明：只有在本 Pass 自己创建 `@exit` / `@llvm.trap` 时才为其标注 `noreturn` / `nounwind` / `cold`。模块已存在同名声明时：
  - 类型完全一致 → 复用，但不改动其属性；
  - 类型不同但可按自身签名传入退出码（如 `i32 @exit(i32)`、变参 `void @exit(i32, ...)`）→ 按原声明类型调用，绝不以错误函数类型调用；
  - 无法兼容（如 `void @exit()`）→ 创建 `internal` 定义 `@albedollvm.exit(i32)`（必要时加数字后缀），函数体为 `call void @llvm.trap()` + `unreachable`，不调用不兼容的原符号，也不假装调用 libc `exit`。若 `@llvm.trap` 缺失或类型不对，先创建正确类型的 `llvm.trap` 声明再调用它。属性只加在该专有定义上。
  插入的终止调用统一标注 `noreturn` / `nounwind` / `cold`。
- 对直接调用点（`call` / `invoke` / `callbr`）：按基本块指令顺序收集后从后往前改写。在原指令前插入终止调用；若同块后续还有调用，只删除本条 call，避免 `change_to_unreachable` 删掉已经改写的终止调用。块内最后一处调用以及 `invoke` / `callbr` 仍改为 `unreachable` 并删除其后指令。保留原有 operand bundle，终止调用统一使用被调函数的调用约定（C）。
- `redirect_indirect = true` 时，对仍需保留的 panic 外部声明仅在存在可重定向引用时创建内部终止桩 `@albedollvm.panic_stub.N`，并把非直接调用的指令引用与「初始化器就是该符号」的全局变量重定向到桩；聚合常量 / `GlobalAlias` / `ConstantExpr` 中的引用保持原样并输出 debug 日志。
- 未命中任何目标或无需改写（含仅有聚合常量 / `GlobalAlias` 引用、直接调用点位于 `naked` 函数）时保持 IR 不变；有改写时输出统计日志并返回 `PreservedAnalyses::None`。
- 插件注册时在该 Pass 后还会追加 LLVM 的 `adce` 与 `globaldce` 清理死代码。

## 限制与注意

- 该 Pass 读取 `target_func` 规则（规则键 `rust_remove_panic`，可覆盖 `mode` / `exit_code`）；`ModulePass::name()` 与日志标签使用 `RustRemovePanic`。
- 只对**已定义**的 panic 相关函数清空函数体；对仅存在于本模块的外部声明（例如由标准库或上游 crate 提供的真实 panic 实现），不会也无法清空其函数体，只替换本模块中的直接调用点。间接调用（函数指针、全局常量别名等）不在调用点替换范围内：若目标为已定义函数，间接调用会进入被清空的函数体并按配置终止；若目标仅为外部声明，则仍会进入真实的 panic 实现。
- 依赖 `catch_unwind` 的测试（`stress_cargo` 的 `panic-probes` feature）与本 Pass 语义冲突，压测时需使用 `--no-default-features` 关闭。
- `exit` 模式会引入对 C 标准库 `exit` 的调用；零导入场景应选择 `trap` 模式。
