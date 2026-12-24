# RemoveLeak (`rl`)

清理 LLVM 模块中字符串常量里的路径、密钥、panic / backtrace 提示与运行时指纹。Pass 不修改源码，只改写 LLVM IR 常量（全局初始化器与指令内联常量）中的字节内容。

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
| `HomeDir` | 环境变量 `HOME` / `USERPROFILE` / `HOMEDRIVE` + `HOMEPATH` 指向的路径及其后缀（每个路径同时匹配正反斜杠变体） |
| `RustcLibrary` | `/rustc/<40位hash>/library/...` 路径 |
| `SrcPath` | `src/` 或 `src\` 开头的源码路径（含 `@+~,=` 等常见字符） |
| `RustPanicAndBacktrace` | `panicked at`、`RUST_BACKTRACE`、`RUST_MIN_STACK`、`stack backtrace`、panic / unwrap 提示等 |
| `TokioRuntimeFingerprint` | `tokio-rt-worker`、`TOKIO_*`、`Tokio ...` 等运行时指纹 |

### `[[remove_leak.rules]]`

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `name` | `String` | 空则生成 `unnamed_N` | 规则名；与内置规则同名且校验通过时覆盖内置规则 |
| `min_len` | `usize` | `1` | 匹配跨度的最小字节长度（只约束匹配跨度，不受子串预筛影响；子串预筛使用独立的整串长度下界，不会抬高该值） |
| `max_len` | 可选整数 | 无上限 | 匹配跨度的最大字节长度（不影响整串长度快筛）；`max_len < min_len` 时规则被跳过并告警 |
| `substrings` | `Vec<String>` | `[]` | 非空时需至少包含其中一个子串才进入正则匹配 |
| `regex` | `String` | 必填 | 匹配字节序列的正则；为空或编译失败时规则被跳过并告警 |

## 行为与限制

- 递归扫描全局初始化器与指令操作数中的聚合常量（`ConstantStruct` / `ConstantArray` / `ConstantDataArray` / 向量）：i8 序列按字节串擦除，结构体与嵌套数组逐元素递归，**仅在子元素变化时重建替换**，未变化的子树保持原常量。名字非空的具名结构体按原类型重建，不退化为匿名结构体；重建结果与原类型不一致时跳过写入并告警。`zeroinitializer` / `undef` 初始化器保持原样。匹配到的字节区间会被替换为**等长随机小写字母**，不会改变常量长度或全局布局；匹配区间内的 `0x00` 字节（NUL 终止符）保持不变。
- 宽字符（UTF-16/32 等 16/32/64 位整数元素数组或向量）仅在整段元素的高字节均为 0（即 ASCII 可映射）且序列中存在 0 码元时按低字节序列擦除。没有 NUL 的小整数序列整段跳过，不按“全体元素 ≤ 255”擦除；含非 ASCII 元素的宽数组整体跳过，避免破坏多字节码点。
- 指令操作数中的内联聚合常量同样会被擦除并就地替换（例如 `call void @f([16 x i8] c"...")`）。
- 规则按顺序应用，后续规则看到的是前面规则修改后的内容；`min_len = 0` 会告警并修正为 1，空 `substrings` 项被忽略；`max_len < min_len`、预筛子串长度超过 `max_len`、空 `regex` 或正则编译失败时会告警并跳过该规则。子串预筛只收紧整串长度快筛，不改变用户配置的 `min_len`；配置了 `max_len` 的规则在贪婪匹配超限时会尝试同起点的更短匹配，并允许后续重叠匹配。
- 只覆盖编译期静态常量；堆上拼接或运行期生成的字符串不在处理范围内。元数据（`source_filename`、`MDString`、debug info）不在此 Pass 的改写范围内，需要时由后续阶段单独处理。
- 配置关闭或无需清理时输出调试日志并保持 IR 不变；无可用规则时输出告警日志并跳过；清理完成输出统计日志。
