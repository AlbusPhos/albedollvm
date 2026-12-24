# 零导入构建（Linux PoC）

`resolve_declare` 只能改写 Rust CGU 的 LLVM IR，因此实现零导入（未定义动态符号严格为空）还需要构建期配合：

> 本文描述 Linux ELF 上的严格零导入 PoC。交叉编译到 Windows GNU 目标时 `stub_mem_builtins` 不启用，PE 导入收敛不等同于严格零导入；Windows 交叉编译步骤见 [Windows 交叉编译指南](cross-compile-windows.md)。

## 1. `mem*` libcall 本地化

LLVM 后端会把 `llvm.memcpy` / `llvm.memset` / `llvm.memmove` 和 `core` 的 `bcmp` / `strlen` 展开成 libc 调用。有两种处理方式：

- 启用 compiler-builtins 的 `mem` 特性：`-Z build-std-features=compiler-builtins-mem`；
- 或打开 `[resolve_declare] stub_mem_builtins = true`：Pass 会把当前工具链 `rust-src` 中的**原生** `compiler_builtins::mem` 源码编译成 LLVM IR，作为 hidden weak 定义注入每个 CGU。效果与启用 `compiler-builtins-mem` 相同（解析桩相关的 `bcmp` / `strlen` / `memcpy` / `memmove` / `memset` 全部本地化），需要匹配 LLVM 主版本并安装 `rust-src` 的工具链（stable 工具链亦可；插件加载的 `-Z llvm-plugins` 仍需 nightly）。

## 2. libm 数学内建

`pow` 来自 `llvm.pow.f64`，默认不会出现在 IR 外部声明中。打开 `[resolve_declare] resolve_math_intrinsics = true` 即可将其提升为 `libm` 动态解析。

解析桩默认启用 `lib-unknown-sys` 的 `sys-auto-open`：未命中已加载模块时会在系统库目录中按需加载未载入的 `libm`，无需仅为 `pow` 保留 `-lm`。

## 3. CRT 启动符号

`__libc_start_main` / `__cxa_finalize` / `__gmon_start__` / `_ITM_*` 来自 `crt1.o` / `crti.o` / `crtbegin.o`，不属于任何 Rust CGU。使用 `-nostartfiles` 并提供自定义入口与 `__dso_handle`：

```rust
#[unsafe(no_mangle)]
pub static mut __dso_handle: *mut u8 = core::ptr::null_mut();

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start() -> ! {
    core::arch::naked_asm!(
        "xor ebp, ebp",
        "mov edi, dword ptr [rsp]",   // argc
        "lea rsi, [rsp + 8]",         // argv
        "and rsp, -16",
        "call main",                  // rustc 生成的 C main
        "mov edi, eax",
        "mov eax, 60",
        "syscall",
        "ud2",
    )
}
```

## 配置要点

```toml
[rust_toolchain]
toolchain = "nightly"           # 必须与本项目选择的 LLVM 主版本匹配
allocator = "talc"

[resolve_declare]
enabled = true
other_level = 0
other_pct = 100
stub_mem_builtins = true        # 若已用 build-std-features 则可为 false
resolve_math_intrinsics = true
```

## 构建示例

```bash
RUSTFLAGS="-Z llvm-plugins=/path/to/libalbedollvm.so -C passes=rd \
  -C link-arg=-nostartfiles \
  -C link-arg=-Wl,--no-as-needed -C link-arg=-lc -C link-arg=-Wl,--as-needed" \
OLLVM_CONFIG=/path/to/zero_import.toml \
cargo +nightly build -Z build-std=std,panic_abort,core,alloc \
  -Z build-std-features=compiler-builtins-mem --release
```

## 实测与注意事项

- 在 `tests/passes/resolve_declare/demo_cargo` 的 `allow_crt` 模式上实测：除 CRT / 链接器符号外的导入全部消除，demo 运行期自检正常通过；严格模式使用 `demo_cargo_nostartfiles` + 自定义 `_start`，实测未定义动态符号严格为空（导入表由 harness 通过 `object` crate 解析）。
- 自动加载会执行目标系统库的构造器 / `DllMain`；若部署要求严格“不改变模块集合”，应评估解析桩的 auto-open 行为。
- 自定义 `_start` 绕过了 libc 启动流程，对依赖 `__environ` / `__libc_start_main` 初始化副作用的 std API 需逐项验证。
- 符号白名单是符号选择的默认入口闸门：`whitelist = "strict"`（默认）时只有系统库白名单内的导出会进入后续规则 / 抽样；`extra` 允许带显式 `resolve_declare` `target_func` 规则的符号绕过白名单；`off` 关闭白名单闸门。`deny-exact.txt` / `deny-prefixes.txt` 中的符号在所有模式下始终硬拒绝。详见 [passes/resolve_declare.md](passes/resolve_declare.md) 与 [assets/symbols/README.md](../assets/symbols/README.md)。
