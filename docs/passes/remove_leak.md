# RemoveLeak (`rl`)

清理 LLVM 模块中字符串常量里的路径、密钥、panic / backtrace 提示与运行时指纹。Pass 不修改源码，只改写 LLVM IR 中初始值为 i8 元素 `ConstantDataArray` 的全局变量初始值。

## 配置

```toml
[remove_leak]
enabled = true
enable_builtins = true
# rules = [...] 也可写成 [[remove_leak.rules]] 或 [[remove_leak.rule]]
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | `bool` | `true` | 关闭时直接跳过并输出跳过日志 |
| `enable_builtins` | `bool` | `true` | 是否合并内置规则；同名且校验通过的自定义规则会在原位置覆盖内置规则，校验失败时保留内置规则 |
| `rules` | `Vec<LeakRuleConfig>` | `[]` | 自定义规则列表，别名 `rule` |

内置规则（`enable_builtins = true` 时生效）：

| 规则名 | 匹配内容 |
|---|---|
| `HomeDir` | 环境变量 `HOME` / `USERPROFILE` 指向的路径及其后缀 |
| `RustcLibrary` | `/rustc/<40位hash>/library/...` 路径 |
| `SrcPath` | `src/` 或 `src\` 开头的源码路径 |
| `RustPanicAndBacktrace` | `panicked at`、`RUST_BACKTRACE`、`RUST_MIN_STACK`、`stack backtrace`、panic / unwrap 提示等 |
| `TokioRuntimeFingerprint` | `tokio-rt-worker`、`TOKIO_*`、`Tokio ...` 等运行时指纹 |

### `[[remove_leak.rules]]`

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `name` | `String` | 空则生成 `unnamed_N` | 规则名；与内置规则同名且校验通过时覆盖内置规则 |
| `min_len` | `usize` | `1` | 匹配跨度的最小字节长度；若配置了子串预筛，会被提高到不小于最短子串长度（`min_len = max(min_len, 最短子串长度)`） |
| `max_len` | 可选整数 | 无上限 | 匹配跨度的最大字节长度（不影响整串长度快筛）；`max_len < min_len` 时规则被跳过并告警 |
| `substrings` | `Vec<String>` | `[]` | 非空时需至少包含其中一个子串才进入正则匹配 |
| `regex` | `String` | 必填 | 匹配字节序列的正则；为空或编译失败时规则被跳过并告警 |

## 行为与限制

- 仅处理初始值为 i8 `ConstantDataArray`（字符串常量）的全局变量（不要求全局符号本身带有 constant 标记）；非 i8 常量数组（如 `[4 x i32]`）与 `zeroinitializer` / `undef` 初始化器会被跳过。匹配到的字节区间会被替换为**等长随机小写字母**，不会改变字符串长度或全局布局；匹配区间内的 `0x00` 字节（NUL 终止符）保持不变。
- 规则按顺序应用，后续规则看到的是前面规则修改后的内容；`min_len = 0` 会静默修正为 1，空 `substrings` 项被忽略；`max_len < min_len`、预筛子串长度超过 `max_len`、空 `regex` 或正则编译失败时会告警并跳过该规则。
- 只覆盖编译期静态字符串常量；堆上拼接或运行期生成的字符串不在处理范围内。
- 配置关闭或无需清理时输出调试日志并保持 IR 不变；无可用规则时输出告警日志并跳过；清理完成输出统计日志。
