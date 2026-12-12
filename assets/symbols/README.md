# resolve_declare 系统库白名单资产

这三个文件是 `resolve_declare` 白名单的**唯一事实源**。`build.rs` 在构建期
用 LZ4 压缩到 `OUT_DIR`，`src/utils/conf/default_rules/resolve_declare_whitelist.rs`
通过 `include_bytes!` 嵌入压缩数据，首次查询时用 `LazyLock` 懒解压。

## 文件

| 文件 | 目标平台 | 生成来源 |
|------|----------|----------|
| `elf.symbols` | ELF / Linux / Android | resolver `SYSTEM_DIRS`、musl、Android NDK |
| `macho.symbols` | Mach-O / macOS | macOS SDK `.tbd` 的 resolver 目录（可选 Frameworks） |
| `coff.symbols` | COFF / Windows MSVC / MinGW | System32 + SysWOW64 的 PE 导出表 |

`deny-exact.txt` / `deny-prefixes.txt` 是生成时剔除名单，取自链接单元、CRT、
加载器提供且运行期不可能动态解析的符号。

> 迁移到资产化维护时 `macho.symbols` 为空；首次
> `.github/workflows/symbols.yml` 运行会从 macOS SDK 补全。

## 格式

- 每行一个符号，纯 ASCII；
- 严格按字节序递增，无重复；
- 无空行、无注释、LF 换行、文件末尾有换行；
- Mach-O 使用去掉一个前导 `_` 的逻辑名（例如 `malloc`，不是 `_malloc`）；
- COFF 允许 `_foo@12` / `foo@12` 形式的 32 位修饰名，运行时由 `alt_name()` 匹配。

## 更新

常规开发不需要手工修改这些文件。CI 会定期从系统数据源抓取并开 PR：

```bash
# 校验已提交资产（不联网）
cargo xtask symbols check

# 本地抓取（示例：Linux ELF；--root 可重复）
# 建议使用干净发行版 rootfs/容器，避免把开发机第三方库带入白名单。
cargo xtask symbols fetch --platform elf \
    --root /path/to/rootfs-ubuntu \
    --root /path/to/rootfs-alpine \
    --ndk-dir /path/to/ndk
```

更新流程见 `.github/workflows/symbols.yml`。生成器只负责抓取、合并、剔除、
排序和写入；运行时始终只读取已提交的资产。
