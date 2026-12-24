# SliceObfuscation (`so`)

按规则匹配 LLVM 模块中的常量数组，将其改写为运行期解密调用，隐藏明文常量。`level = 0` 使用传统 `obfstr`，`level = 1..=3` 使用 `obfstr2`。

## 配置

```toml
[slice_obfuscation]
enabled = true
stack_budget = 4096
other_pct = 20
other_pct_wide = 0
max_bytes = 4096
other_level = 1

[[slice_obfuscation.rules]]
name = "SoE2ESecret"
min_len = 24
max_len = 256
substr = ["sk-live-so-e2e-"]
regex = 'sk-live-so-e2e-[0-9a-f]{16}'
level = 2
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | `bool` | `true` | 关闭时输出跳过日志并返回 |
| `stack_budget` | `usize` | `4096` | 单函数栈解密字节预算；上限 `65536`（越界截断），`0` 表示全部使用 Lazy 静态堆模式 |
| `other_pct` | `u8` | `20` | 未命中显式规则时 8-bit 字节串的抽样概率（`0..=100`，越界截断） |
| `other_pct_wide` | `u8` | `0` | 未命中显式规则时 16/32/64/128-bit 元素的抽样概率（`0..=100`，越界截断）；默认 `0` 保持仅对 8-bit 抽样 |
| `max_bytes` | `usize` | `4096` | 单个常量参与混淆的最大字节数；`0` 表示不限制。规则级 `max_bytes` 可覆盖 |
| `other_level` | `u8` | `1` | 抽样命中时使用的等级，越界截断到 `0..=3` |
| `rules` | `Vec<SliceRuleConfig>` | `[]` | 规则列表，别名 `rule` |

### `[[slice_obfuscation.rules]]`

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `name` | `String` | 空则生成 `unnamed_N` | 规则名 |
| `width` | `u8` | `8` | 元素位宽，仅支持 `8` / `16` / `32` / `64` / `128` |
| `len` | 可选整数 | 无 | 精确字节长度；与 `min_len` / `max_len` 互斥 |
| `min_len` / `max_len` | 可选整数 | `1` / 无上限 | 字节长度范围（`min_len = 0` 告警并按 `1` 处理）；配置子序列预筛时会按最短子序列收紧下限 |
| `module` | 可选字符串 | 无 | 仅匹配模块名包含该子串的模块 |
| `substr` | `Vec<String>` | `[]` | 子序列预筛：字符串按 `width` 编码为机器端序字节 |
| `subb64` | `Vec<String>` | `[]` | 子序列预筛：Base64 编码的原始字节 |
| `subarr` | `Vec<u128>` | `[]` | 子序列预筛：整数或 `"0x..."` 字符串，按 `width` 展开 |
| `regex` | 可选字符串 | 无 | 按原始字节匹配的正则 |
| `with_nul` | `bool` | `false` | 要求数据以元素级 NUL 结尾；匹配时先剥离末尾 NUL |
| `exclude` | `bool` | `false` | 排除规则，命中后直接跳过该常量 |
| `level` | `u8` | `1` | 混淆等级，`0` = `obfstr`，`1..=3` = `obfstr2`，越界截断 |
| `max_bytes` | 可选整数 | 继承全局 | 覆盖全局 `max_bytes`；`0` 表示该规则不限制长度 |

规则约束：

- `substr` / `subb64` / `subarr` 至多启用一种；
- 必须在 `substr`/`subb64`/`subarr`、`regex`、`module` 中至少配置一项匹配器；
- `substr` 编码规则：8-bit 直接 UTF-8 字节，16-bit 为 UTF-16 机器端序，32/64/128-bit 按字符码点转为对应宽度整数再按机器端序编码；
- 无效规则（非法 `width`、长度冲突、正则非法、解码失败、`with_nul` 冲突等）会告警并被忽略。

## 行为与限制

- 仅候选纯常量全局数组（直接数组成员或单字段 struct 包裹的数组，地址空间为 0），且必须有指令级引用；无指令引用的常量会跳过。元素类型支持 8/16/32/64/128 位整数，以及 `half` / `float` / `double`（按同宽整数位模式混淆，使用方仍按原类型读取）；`i1` 或非 8 倍位宽等不支持的元素形态会记录明确拒绝日志并保持不变。
- 匹配判定顺序：`exclude` 规则优先（命中即排除）；否则取第一条命中的启用规则；未命中显式规则时按 `other_pct` 对 8-bit 字节串抽样，按 `other_pct_wide` 对 16/32/64/128-bit 元素抽样（默认 `0` 仅抽样 8-bit）。
- 优先为每个父函数分别选择单函数栈预算内的非 Lazy 栈解密（按 `level` 降序、字节数升序、引用数升序分配预算；跨函数引用会分别计入各父函数预算并为每个父函数生成独立栈缓冲区）；任一父函数超出预算或存在不安全的跨函数/不可栈解密引用时，该常量使用 Lazy 静态堆解密。栈预算在生成运行期代码前按计划一次性预留，后续运行时构建失败只会跳过对应改写而不会超用预算。
- 栈模式对调用点的安全判定会保守拒绝 `musttail` 调用本身，以及 `byval` / `inalloca` / `sret` / `preallocated` 实参（即使同时带有不捕获属性）。`sret` 是输出槽，调用后清零会毁掉返回值；`inalloca` / `preallocated` 必须来自特定的调用者分配，不能换成解密缓冲区。operand bundle 逐个输入检查是否等于或派生自缓冲区指针（真正捕获时才拒绝）。`llvm.memcpy.*` / `llvm.memmove.*` / `llvm.memcmp.*` 的只读豁免仅适用于无函数体的声明且符号名按 `.` 分段精确匹配这些前缀，其余调用仍要求对应指针参数带有不捕获属性（调用点或被调函数均可；LLVM 21/22 为 `nocapture`，LLVM 23 起为等价的 `captures(none)`）。函数内无关的 `musttail` 调用不影响其它候选使用栈模式；`musttail` 紧邻的 `ret` 会跳过收尾擦除以保持 IR 合法。
- 栈模式改写后会在每个非 GEP 用户指令后以及父函数的每个 `ret` 前插入 volatile `llvm.memset` 清零栈缓冲区，覆盖经 GEP 派生读取等延迟到函数返回前才回收的路径，避免明文长期留在栈上。
- 经 `ConstantExpr` 间接引用的常量在改写时会以运行期解密结果为叶子物化为普通指令（`getelementptr` / `ptrtoint` 等，含 PHI 入边）；因存在非直接指令引用，这类常量固定使用 Lazy 模式。
- Lazy 模式的堆缓冲区仅保证元素自然对齐（`level = 0` 的桩返回 16 字节对齐结构体内的数据指针，可保留最高 16 字节对齐）。改写前会用带节点预算的工作表扫描指针派生链，覆盖 GEP / PHI / select、`ptrtoint` 后经整数算术或整数转换（`add` / `sub` / `mul` / `and` / `or` / `xor` / 移位 / `trunc` / `zext` / `sext`）再 `inttoptr` 的 load，以及结果为 `<N x ptr>` 的向量 GEP 再 `extractelement` 的 load。load/store/atomicrmw/cmpxchg 的 align 不会降到访问类型大小以下；`llvm.memcpy.element.unordered.atomic` / `memmove` / `memset` 的 align 参数属性必须保留且不小于元素大小。跟不住的操作码、超出节点预算、无法满足的对齐下限，或 `byval` / `inalloca` / `sret` / `preallocated` 实参，都会让整段常量保持原样，而不是先替换指针再留下高对齐或非法 ABI 访问。可以安全降级时，普通调用参数上高于自然对齐的 `align` 属性仍会被移除。
- 链接 rs2ir 生成模块前会校验其 target triple / DataLayout 与宿主模块一致；不一致（例如交叉编译未配置 `[rust_toolchain] target`）时记录错误并跳过链接，不修改宿主模块。改写指令引用后，若内部/私有全局常量已无任何引用则删除明文符号；外部可见全局常量保留其定义与明文初始化器（不擦除明文，避免破坏外部链接/使用者语义）。交叉编译配置见 [Windows 交叉编译指南](../cross-compile-windows.md)。
- 插件生成运行期解密代码依赖 `src/utils/ir_utils/stubs/`、`src/utils/ir_utils/rs2ir/` 与 `[rust_toolchain]` 配置，需要匹配的 Rust 工具链；触发 `-Z build-std` 回退时还需 `rust-src`（`stub_mem_builtins` 等内部编译路径会注入 `RUSTC_BOOTSTRAP=1`，stable 工具链配合 `rust-src` 也可用）。
