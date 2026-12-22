# resolve_declare 系统库白名单资产

这三个文件是 `resolve_declare` 白名单的**唯一事实源**。`build.rs` 在构建期
用 LZ4 压缩到 `OUT_DIR`，`src/utils/conf/default_rules/resolve_declare_whitelist.rs`
通过 `include_bytes!` 嵌入压缩数据，首次查询时用 `LazyLock` 懒解压，之后使用
零分配的字节行内二分查找。Pass 的选择流程见
[`docs/passes/resolve_declare.md`](../../docs/passes/resolve_declare.md)。

## 文件

| 文件 | 目标平台 | 生成来源 |
|------|----------|----------|
| `elf.symbols` | ELF / Linux / Android | resolver `SYSTEM_DIRS`、musl、Android NDK |
| `macho.symbols` | Mach-O / macOS | macOS SDK `.tbd` 的 resolver 目录（可选 Frameworks） |
| `coff.symbols` | COFF / Windows MSVC / MinGW | System32 + SysWOW64 的 PE 导出表 |

`deny-exact.txt` / `deny-prefixes.txt` 是生成时剔除名单，取自链接单元、CRT、
加载器提供且运行期不可能动态解析的符号（如 `__dso_handle`、`_start`、
`__libc_start_main`、ELF 版本节点与历史伪符号）。

## 抓取规则

- ELF 扫描 `lib-unknown-sys` 的 `SYSTEM_DIRS`（`/lib*`、`/usr/lib*` 及各
  multiarch 目录），只收录 resolver 能成功返回的符号：过滤 TLS、地址 0、
  hidden/internal 可见性以及非 `GLOBAL/WEAK/GNU_UNIQUE` binding。
- Mach-O 默认扫描 resolver auto-open 目录 `usr/lib`、`usr/lib/system`、`System/Cryptexes/OS/usr/lib`、`Library/Apple/usr/lib`；
  需要放宽到 Frameworks 时显式加 `--macos-frameworks`。`.tbd` 只收
  `symbols` / `weak-def-symbols`，跳过 `thread-local-symbols`。
- COFF 同时收录 `_foo@12` 等 32 位修饰名，供 `alt_name()` 回退匹配。
- 生成时按 `deny-exact.txt` / `deny-prefixes.txt` 剔除条目。
- 每个数据源输出扫描统计（扫描 / 解析成功 / 跳过 / 解析失败 / 跳过符号）；任一文件解析失败，或跳过文件数超过阈值（64）即报错并拒绝产出白名单，避免写入残缺资产。
- `cargo xtask symbols fetch` 在所有平台抓取成功后才落盘；`write_symbols` 通过同目录临时文件 + rename 原子替换（内容未变化时不改写），写盘失败不会丢失旧资产。

## 格式

- 每行一个符号，纯 ASCII；
- 严格按字节序递增，无重复；
- 无空行、无注释、LF 换行、文件末尾有换行；
- Mach-O 使用去掉一个前导 `_` 的逻辑名（例如 `malloc`，不是 `_malloc`）；
- COFF 允许 `_foo@12` / `foo@12` 形式的 32 位修饰名，运行时由 `alt_name()` 匹配。

格式由 `build.rs` 与 `cargo xtask symbols check` 双重校验。

## 更新

日常开发不需要手工修改这些文件，只需离线校验：

```bash
cargo xtask symbols check
```

确需刷新符号表时，使用 `cargo xtask symbols fetch` 并指向**干净的系统发行版
rootfs / SDK**，严禁直接扫描宿主开发机系统目录（避免混入第三方库符号）：

```bash
# Linux ELF；--root 可重复
cargo xtask symbols fetch --platform elf \
    --root /path/to/rootfs-ubuntu \
    --root /path/to/rootfs-alpine \
    --ndk-dir /path/to/ndk

# Windows COFF
cargo xtask symbols fetch --platform coff --windows-root /path/to/Windows

# macOS Mach-O
cargo xtask symbols fetch --platform macho --macos-sdk "$(xcrun --show-sdk-path)"
```

CI 每月自动执行一次上游符号抓取并提交更新 PR（`.github/workflows/symbols.yml`）；
push 触发时仅当 commit message 包含 `[update-symbols]` 标记才会执行抓取任务。
生成器只负责抓取、合并、剔除、排序和写入；运行时始终只读取已提交的资产。
