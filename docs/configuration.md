# 配置参考

## 配置文件查找顺序

插件按以下顺序查找配置：

1. 环境变量 `OLLVM_CONFIG` 指向的文件；
2. 当前工作目录下的 `ollvm.toml`；
3. 都没有时使用内置默认值。

显式配置读取或 TOML 解析失败时输出告警并回退默认配置。配置在插件进程内通过 `LazyLock` 只加载一次，并依次调用各模块的 `finalize()` 做校验与归一。

完整示例配置见仓库根目录的 [`ollvm.toml`](../ollvm.toml)。

## 顶层配置结构

| 配置段 | 用途 | 详细说明 |
|---|---|---|
| `[rust_toolchain]` | rs2ir 编译运行期桩使用的 Rust 工具链与分配器策略 | 本页下方 |
| `[[target_func.rules]]` | 跨 Pass 选函数 / 选符号规则引擎 | 本页下方 |
| `[remove_leak]` | 字符串敏感信息擦除 | [passes/remove_leak.md](passes/remove_leak.md) |
| `[rust_remove_panic]` | panic 函数与调用点移除 | [passes/rust_remove_panic.md](passes/rust_remove_panic.md) |
| `[slice_obfuscation]` | 常量数组混淆 | [passes/slice_obfuscation.md](passes/slice_obfuscation.md) |
| `[resolve_declare]` | 零导入动态符号解析 | [passes/resolve_declare.md](passes/resolve_declare.md) |
| `[basic_block_split]` | 基本块切分混淆 | [passes/basic_block_split.md](passes/basic_block_split.md) |

### `[rust_toolchain]`

```toml
[rust_toolchain]
toolchain = "stable"                # 必须与启用的 llvm* 特性主版本匹配
target = "x86_64-unknown-linux-gnu" # 可选，目标三元组
target_dir = "/tmp/albedollvm"      # 必须是绝对路径，别名 build_dir
allocator = "talc"                  # talc | libc | std，默认 talc
talc_heap_size = 4194304            # 4096..=1 GiB，别名 heap_size
```

| 字段 | 默认值 | 说明 |
|---|---|---|
| `toolchain` | `"stable"` | 合法形式：`stable`、`beta`、`nightly[-YYYY-MM-DD]` 或版本号 `X.Y[.Z]`；可带前导 `+`；无效值告警并回退 `stable` |
| `target` | 无 | 可选目标三元组（2~4 段）；空值视为未设置 |
| `target_dir` | 临时目录下 `albedollvm/target_YYYY_MM_DD` | 必须是 POSIX / Windows 盘符 / UNC 绝对路径，不能包含 `.` / `..` 段；别名 `build_dir` |
| `allocator` | `"talc"` | `"talc"` / `"libc"` / `"std"`；用于运行期桩的临时 no_std 工程 |
| `talc_heap_size` | `4194304`（4 MiB） | `talc` 静态堆大小，合法范围 `4096` ~ `1073741824` 字节；别名 `heap_size` |

`target_dir` 下的缓存会被复用于 rs2ir 生成的临时工程；工具链或分配器变化会自动使用不同的缓存标签。

### `[[target_func.rules]]`

用于显式选择或排除函数 / 符号，不负责概率与等级（概率与等级在对应 Pass 自己的配置段或规则 `level` 中设置）。

```toml
[[target_func.rules]]
func = "mix64"
path = ["demo"]
pass = ["pass2", "pass3"]  # 键名 passes，别名 pass；可为字符串或数组
exclude = false

[[target_func.rules]]
func = "VirtualProtect"
pass = ["resolve_declare"]
scope = "import"
level = 3
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `func` | 可选字符串 | 无 | 目标函数 / 符号名；不填则匹配 `path` 下所有函数 |
| `path` | 字符串或数组 | `[]` | 模块 / 命名空间 / 类型路径段列表 |
| `passes` | 字符串或数组 | `[]` | 生效 Pass 名（别名 `pass`）；为空表示全部 Pass 通配 |
| `exclude` | `bool` | `false` | 排除规则；命中后优先于启用规则 |
| `scope` | 字符串 | `"any"` | `any` / `import`（别名 `imports`、`external`）/ `definition`（别名 `declaration`、`def`、`defined`） |
| `level` | 可选整数 | 无 | 覆盖 Pass 等级，有效范围 `0..=3`，大于 3 在 `finalize()` 中截断为 3 |

匹配与决策语义：

- `passes` 中的 Pass 名与各 Pass 的 `PASS_NAME` **逐字符精确匹配**；现有 Pass 的取值见 [passes/README.md](passes/README.md)；
- `exclude = true` 的排除规则优先级高于启用规则；
- 否则取第一条命中的启用规则；显式指定给其他 Pass 的符号会让当前 Pass 跳过；
- 未命中任何规则时返回 `Abstain`，交由 Pass 自身的 `prob_pct` / `other_pct` 概率参数决定；
- `func` 与 `path` 均为空的规则会在 `finalize()` 中被忽略；`level > 3` 会告警并截断。

## 配置编写规范（贡献者）

配置结构体需使用 `#[serde(default)]` 并手写 `impl Default`；校验与归一放在 `finalize()` 中（只告警并就地修正，禁止 panic）。完整规范见 [CONTRIBUTING.md](../CONTRIBUTING.md) §4.1。
