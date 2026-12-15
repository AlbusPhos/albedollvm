// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/common/mod.rs

#![allow(dead_code)]

use llvm_pass::LLVM_VERSION_MAJOR;
use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

static PLUGIN_DYLIB_PATH: LazyLock<PathBuf> = LazyLock::new(|| {
    let root = manifest_dir();
    let target_dir = root.join(format!("target/test-plugin-llvm{LLVM_VERSION_MAJOR}"));

    let llvm_feature = format!("llvm{LLVM_VERSION_MAJOR}");
    let status = Command::new(env!("CARGO"))
        .args([
            "build",
            "--release",
            "--lib",
            "--no-default-features",
            "--features",
            &llvm_feature,
        ])
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target_dir)
        .status()
        .expect("Failed to invoke cargo to build albedollvm");
    assert!(status.success(), "Failed to build albedollvm plugin");

    let dylib_name = format!(
        "{}albedollvm.{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_EXTENSION
    );
    let dylib_path = target_dir.join("release").join(dylib_name);
    assert!(
        dylib_path.exists(),
        "Plugin dylib not found at {:?}",
        dylib_path
    );
    dylib_path
});
static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);
static TARGET_DIR_LOCKS: LazyLock<Mutex<HashMap<PathBuf, &'static Mutex<()>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// 某个 Pass 的测试项目目录，例如 `tests/passes/resolve_declare`。
pub fn pass_dir(pass: &str) -> PathBuf {
    manifest_dir().join("tests/passes").join(pass)
}

/// 某个 Pass 的 LLVM IR 测试样本目录 / 文件。
pub fn demo_llvm_ir(pass: &str, file_name: &str) -> PathBuf {
    pass_dir(pass).join("demo_llvm_ir").join(file_name)
}

/// 某个 Pass 的 Cargo 端到端 demo 工程目录。
pub fn cargo_demo(pass: &str) -> PathBuf {
    pass_dir(pass).join("demo_cargo")
}

/// Linux 交叉编译 Windows 测试使用的目标三元组。
pub const WINDOWS_GNU_TARGET: &str = "x86_64-pc-windows-gnu";

/// 各 Pass 共用的独立压测样例工程（`tests/samples/poj_cargo`）。
pub fn stress_sample() -> PathBuf {
    manifest_dir().join("tests/samples/poj_cargo")
}

pub const STRESS_SAMPLE_PACKAGE: &str = "poj_cargo";

/// 压测样例 profile：`opt-level = 3` + fat LTO + 单 CGU + unwind。
pub const STRESS_SAMPLE_PROFILE: &str = "gate";

/// 压测样例单次运行超时。
pub const STRESS_SAMPLE_TIMEOUT: Duration = Duration::from_secs(600);

/// 某个 Pass 的 `-nostartfiles` Cargo 端到端 demo 工程目录。
pub fn cargo_demo_nostartfiles(pass: &str) -> PathBuf {
    pass_dir(pass).join("demo_cargo_nostartfiles")
}

pub fn default_target() -> &'static str {
    if cfg!(target_os = "windows") {
        "x86_64-pc-windows-gnullvm"
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "aarch64-apple-darwin"
        } else {
            "x86_64-apple-darwin"
        }
    } else {
        "x86_64-unknown-linux-gnu"
    }
}

/// 测试 TOML 中的工具链占位符。
pub const TEST_TOOLCHAIN_PLACEHOLDER: &str = "__TEST_TOOLCHAIN__";

pub mod toolchain;
pub use toolchain::{test_toolchain, test_toolchain_for_build_std};

/// 仅在出现占位符时探测工具链，避免纯 IR 测试依赖本机工具链。
fn expand_test_toml(content: &str) -> String {
    if content.contains(TEST_TOOLCHAIN_PLACEHOLDER) {
        content.replace(TEST_TOOLCHAIN_PLACEHOLDER, test_toolchain())
    } else {
        content.to_owned()
    }
}

/// 获取插件 dylib；整个测试生命周期只构建一次。
pub fn get_plugin_dylib() -> &'static Path {
    &PLUGIN_DYLIB_PATH
}

fn temp_file(prefix: &str, ext: &str) -> PathBuf {
    let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    env::temp_dir().join(format!("albedollvm_{prefix}_{pid}_{id}.{ext}"))
}

/// 使用 `opt-<LLVM_VERSION_MAJOR>` 运行指定 Pass 与临时 TOML 配置，返回 (输出 IR, 插件日志)。
///
/// `pass` 指定 `tests/passes/<pass>/demo_llvm_ir/` 下的 IR 样本目录。
pub fn run_opt(
    pass: &str,
    ir_file_name: &str,
    passes: &str,
    toml_content: &str,
) -> (String, String) {
    let plugin = get_plugin_dylib();
    let ir_file = demo_llvm_ir(pass, ir_file_name);
    let opt_bin = format!("opt-{LLVM_VERSION_MAJOR}");

    let cfg_file = temp_file("cfg", "toml");
    let out_ir_file = temp_file("out", "ll");
    fs::write(&cfg_file, expand_test_toml(toml_content)).expect("write temp config");

    let output = Command::new(&opt_bin)
        .env("OLLVM_CONFIG", &cfg_file)
        .env("OLLVM_LOG_LEVEL", "DEBUG")
        .env("OLLVM_LOG_COLOR", "always")
        .arg(format!("-load-pass-plugin={}", plugin.display()))
        .arg(format!("-passes={passes}"))
        .arg("-S")
        .arg("-o")
        .arg(&out_ir_file)
        .arg(&ir_file)
        .output()
        .unwrap_or_else(|e| panic!("Failed to execute {opt_bin}: {e}"));

    let _ = fs::remove_file(&cfg_file);

    let mut stdout_logs = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.is_empty() {
        stdout_logs.push_str(&stderr);
    }
    assert!(
        output.status.success(),
        "`{opt_bin}` failed:\nlogs:\n{stdout_logs}"
    );

    let ir_out = fs::read_to_string(&out_ir_file).expect("read output IR");
    let _ = fs::remove_file(&out_ir_file);

    (ir_out, stdout_logs)
}

/// 端到端构建的可选参数
pub struct CargoBuildOptions<'a> {
    /// 要构建的工程目录
    pub project_dir: PathBuf,
    /// 工程 package 名，同时是产物二进制名
    pub package: &'a str,
    /// Cargo profile（如 `release` / `gate`）
    pub profile: &'a str,
    pub suite_tag: &'a str,
    pub passes: &'a str,
    pub custom_toml: Option<&'a str>,
    /// 目标三元组；`None` 时回退到 `OLLVM_TEST_TARGET` 环境变量或 `default_target()`。
    /// 交叉编译时传入例如 `Some("aarch64-unknown-linux-gnu")`。
    pub target: Option<&'a str>,
    /// 追加到 RUSTFLAGS 末尾的链接参数 / 编译参数（需自带前导空格）
    pub extra_rustflags: &'a str,
    /// 传给 `cargo build --features` 的 feature 列表
    pub cargo_features: &'a [&'a str],
    /// 是否传入 `--no-default-features`
    pub no_default_features: bool,
}

/// 压测样例的单次构建配置。
#[derive(Default)]
pub struct StressOptions<'a> {
    /// 用于区分构建产物目录，同一配置必须使用固定值以复用依赖缓存
    pub suite_tag: &'a str,
    /// 挂载到样例上的 Pass 列表（`-C passes=`）
    pub passes: &'a str,
    /// `None` 时使用仓库根目录的 `ollvm.toml`
    pub custom_toml: Option<&'a str>,
    /// 追加到 RUSTFLAGS 末尾的链接参数 / 编译参数（需自带前导空格）
    pub extra_rustflags: &'a str,
    /// 传给 `cargo build --features` 的 feature 列表
    pub cargo_features: &'a [&'a str],
    /// 是否传入 `--no-default-features`（关闭依赖 panic / unwind 的探测项）
    pub no_default_features: bool,
}

/// 使用指定 Pass 的 `demo_cargo`、passes 和可选的自定义 TOML 配置编译真实工程，
/// 返回编译后的二进制路径。
pub fn build_demo_atest(
    pass: &str,
    suite_tag: &str,
    passes: &str,
    custom_toml: Option<&str>,
) -> PathBuf {
    build_demo_atest_for_target(pass, suite_tag, passes, custom_toml, None)
}

/// 与 [`build_demo_atest`] 相同，但显式指定目标三元组（用于交叉编译测试）。
pub fn build_demo_atest_for_target(
    pass: &str,
    suite_tag: &str,
    passes: &str,
    custom_toml: Option<&str>,
    target: Option<&str>,
) -> PathBuf {
    build_demo_atest_with(CargoBuildOptions {
        project_dir: cargo_demo(pass),
        package: "atest",
        profile: "release",
        suite_tag,
        passes,
        custom_toml,
        target,
        extra_rustflags: "",
        cargo_features: &[],
        no_default_features: false,
    })
}

/// 串行化同一测试进程内的压测构建。
///
/// 同一测试二进制里的用例默认并行执行；压测样例带 fat LTO，多个构建并发时内存
/// 占用叠加，容易在 CI 上触发 OOM。
static STRESS_BUILD_LOCK: Mutex<()> = Mutex::new(());

/// 用指定 Pass 与配置构建公共压测样例，返回编译后的二进制路径。
pub fn build_stress_sample(opts: StressOptions<'_>) -> PathBuf {
    let _lock = STRESS_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_cargo_project(CargoBuildOptions {
        project_dir: stress_sample(),
        package: STRESS_SAMPLE_PACKAGE,
        profile: STRESS_SAMPLE_PROFILE,
        target: None,
        suite_tag: opts.suite_tag,
        passes: opts.passes,
        custom_toml: opts.custom_toml,
        extra_rustflags: opts.extra_rustflags,
        cargo_features: opts.cargo_features,
        no_default_features: opts.no_default_features,
    })
}

/// 可指定工程、追加 rustflags / cargo features 的端到端构建入口。
pub fn build_demo_atest_with(opts: CargoBuildOptions<'_>) -> PathBuf {
    build_cargo_project(opts)
}

/// 使用匹配的工具链 + `-Z build-std` 编译任意测试工程，返回产物二进制路径。
/// 插件更新会使对应 target 目录整体重建。
pub fn build_cargo_project(opts: CargoBuildOptions<'_>) -> PathBuf {
    let CargoBuildOptions {
        project_dir,
        package,
        profile,
        suite_tag,
        passes,
        custom_toml,
        target,
        extra_rustflags,
        cargo_features,
        no_default_features,
    } = opts;
    let root = manifest_dir();
    // 先完成工具链选择：缺少 rust-src 时在构建插件前就给出明确错误。
    let toolchain = format!("+{}", test_toolchain_for_build_std());
    let plugin = get_plugin_dylib();
    let target = target.map(ToOwned::to_owned).unwrap_or_else(|| {
        env::var("OLLVM_TEST_TARGET").unwrap_or_else(|_| default_target().to_string())
    });

    let target_dir = root.join(format!(
        "target/test-{package}-llvm{LLVM_VERSION_MAJOR}-{suite_tag}"
    ));

    // remove_dir_all 在 Cargo 文件锁之外，需按 target 目录串行化清理与构建。
    let dir_lock = {
        let mut locks = TARGET_DIR_LOCKS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *locks
            .entry(target_dir.clone())
            .or_insert_with(|| Box::leak(Box::new(Mutex::new(()))))
    };
    let _target_lock = dir_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let cfg_path = match custom_toml {
        Some(content) => {
            let p = temp_file(suite_tag, "toml");
            fs::write(&p, expand_test_toml(content)).expect("write custom toml");
            p
        }
        None => root.join("ollvm.toml"),
    };

    let stamp_file = target_dir.join(".plugin_stamp");
    let plugin_mtime = fs::metadata(plugin).and_then(|m| m.modified()).ok();
    let stamp_mtime = fs::metadata(&stamp_file).and_then(|m| m.modified()).ok();

    let target_dir_ready = target_dir.join("CACHEDIR.TAG").is_file();
    if plugin_mtime != stamp_mtime || !target_dir_ready {
        let _ = fs::remove_dir_all(&target_dir);
        fs::create_dir_all(&target_dir).expect("create target_dir");
    } else {
        let _ = Command::new("cargo")
            .args([
                toolchain.as_str(),
                "clean",
                "-p",
                package,
                "--profile",
                profile,
                "--target",
                &target,
            ])
            .arg("--target-dir")
            .arg(&target_dir)
            .current_dir(&project_dir)
            .status();
    }

    // 交叉编译时按 target triple 判断，而不是宿主 OS。
    let target_feature = if target.contains("windows") {
        " -C target-feature=+crt-static"
    } else {
        ""
    };
    let rustflags = format!(
        "-Z llvm-plugins={} -C passes={}{}{}",
        plugin.display(),
        passes,
        target_feature,
        extra_rustflags
    );

    let mut build_cmd = Command::new("cargo");
    build_cmd.args([
        toolchain.as_str(),
        "build",
        "-Z",
        "build-std=std,panic_abort,core,alloc",
        "--profile",
        profile,
        "--target",
        &target,
    ]);
    if !cargo_features.is_empty() {
        build_cmd.arg("--features").arg(cargo_features.join(","));
    }
    if no_default_features {
        build_cmd.arg("--no-default-features");
    }
    let status = build_cmd
        .arg("--target-dir")
        .arg(&target_dir)
        .current_dir(&project_dir)
        .env_remove("RUSTC_WRAPPER")
        .env("RUSTC_BOOTSTRAP", "1")
        // 让 rs2ir 编译运行期桩时使用与本次 Cargo 构建一致的目标三元组。
        .env("OLLVM_TEST_TARGET", &target)
        .env("OLLVM_CONFIG", &cfg_path)
        .env("OLLVM_LOG_LEVEL", "INFO")
        .env("OLLVM_LOG_COLOR", "always")
        .env("RUSTFLAGS", &rustflags)
        .status()
        .expect("Failed to execute cargo +nightly build for pass demo");

    if status.success()
        && let Some(mtime) = plugin_mtime
        && let Ok(f) = fs::File::create(&stamp_file)
    {
        let _ = f.set_modified(mtime);
    }

    if custom_toml.is_some() {
        let _ = fs::remove_file(&cfg_path);
    }

    assert!(
        status.success(),
        "Building {} at {} with passes={passes} failed",
        package,
        project_dir.display()
    );

    let exe_suffix = if target.contains("windows") {
        ".exe"
    } else {
        ""
    };
    let bin_name = format!("{package}{exe_suffix}");
    let bin_path = target_dir.join(&target).join(profile).join(bin_name);
    assert!(
        bin_path.exists(),
        "Compiled binary not found: {:?}",
        bin_path
    );
    bin_path
}

fn is_windows_exe(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

/// 非 Windows 宿主运行 PE 产物所需的 Wine 程序（`wine` 或 `wine64`）。
fn wine_program() -> &'static str {
    static WINE: LazyLock<&'static str> = LazyLock::new(|| {
        for program in ["wine", "wine64", "wine64-stable"] {
            let available = Command::new(program)
                .arg("--version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if available {
                return program;
            }
        }
        panic!(
            "运行 Windows 交叉编译测试需要安装 Wine：Linux 可安装 wine/wine64；\
             macOS 请使用 Gcenx Wine 构建（Homebrew wine-stable cask 已被禁用）"
        );
    });
    *WINE
}

/// 运行一个已构建的测试二进制，超过 `timeout` 则强制终止并返回 `Err`。
///
/// 在非 Windows 宿主上遇到 `.exe` 时自动通过 Wine 运行；
/// stdout / stderr 分别由独立线程排空，避免输出填满管道导致子进程阻塞。
fn run_binary_with_timeout(bin: &Path, args: &[&str], timeout: Duration) -> Result<Output, String> {
    let mut command = if !cfg!(windows) && is_windows_exe(bin) {
        let mut cmd = Command::new(wine_program());
        cmd.arg(bin);
        cmd.env("WINEDEBUG", "-all");
        cmd.env("WINEDLLOVERRIDES", "winedbg.exe=d;mscoree,mshtml=");
        cmd
    } else {
        Command::new(bin)
    };
    let mut child = command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|err| panic!("无法运行 {}: {err}", bin.display()));

    fn drain<R: Read + Send + 'static>(reader: Option<R>) -> thread::JoinHandle<Vec<u8>> {
        thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut reader) = reader {
                let _ = reader.read_to_end(&mut buf);
            }
            buf
        })
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());

    let deadline = Instant::now() + timeout;
    let mut poll_interval = Duration::from_millis(1);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(err) => break Err(err.to_string()),
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break Err(format!("超过 {} 秒未结束，已强制终止", timeout.as_secs()));
        }
        thread::sleep(poll_interval);
        poll_interval = (poll_interval * 2).min(Duration::from_millis(50));
    };

    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    match status {
        Ok(status) => Ok(Output {
            status,
            stdout,
            stderr,
        }),
        Err(reason) => Err(format!("{reason}\n{}", render_output(&stdout, &stderr))),
    }
}

/// 把子进程的 stdout / stderr 拼成便于在断言信息中阅读的文本
fn render_output(stdout: &[u8], stderr: &[u8]) -> String {
    format!(
        "--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr)
    )
}

/// 运行测试二进制，返回其退出状态与全部输出；超时或无法启动时 panic。
///
/// 退出状态是否成功由调用方按用例需要自行断言。
pub fn run_capturing(bin: &Path, args: &[&str], timeout: Duration) -> Output {
    run_binary_with_timeout(bin, args, timeout)
        .unwrap_or_else(|reason| panic!("运行 {} 失败: {reason}", bin.display()))
}

/// 运行 Pass 效果验证 demo（`atest`），要求它在超时前成功退出。
pub fn run_demo(bin: &Path, args: &[&str]) {
    let output = run_capturing(bin, args, Duration::from_secs(120));
    assert!(
        output.status.success(),
        "{} 以 {} 退出\n--- stdout ---\n{}\n--- stderr ---\n{}",
        bin.display(),
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// 运行公共压测样例：全部检查项必须通过，且进程在 [`STRESS_SAMPLE_TIMEOUT`] 内结束。
pub fn run_stress_sample(bin: &Path) {
    let output = run_capturing(bin, &[], STRESS_SAMPLE_TIMEOUT);
    assert!(
        output.status.success(),
        "压测样例存在失败项（{}）\n--- stdout ---\n{}\n--- stderr ---\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    print!("{}", String::from_utf8_lossy(&output.stdout));
}

fn le_u16(bytes: &[u8], off: usize) -> Option<u16> {
    let raw = bytes.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes(raw.try_into().ok()?))
}

fn le_u32(bytes: &[u8], off: usize) -> Option<u32> {
    let raw = bytes.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes(raw.try_into().ok()?))
}

fn le_u64(bytes: &[u8], off: usize) -> Option<u64> {
    let raw = bytes.get(off..off.checked_add(8)?)?;
    Some(u64::from_le_bytes(raw.try_into().ok()?))
}

/// 读取 `off` 处的 NUL 结尾字符串
fn cstr_at(bytes: &[u8], off: usize) -> Option<String> {
    let tail = bytes.get(off..)?;
    let end = tail.iter().position(|&byte| byte == 0)?;
    Some(String::from_utf8_lossy(&tail[..end]).into_owned())
}

/// 解析 ELF64（小端）的 `.dynsym`，返回所有 `SHN_UNDEF` 动态符号名
fn elf_undefined_dynamic_symbols(bytes: &[u8]) -> Option<BTreeSet<String>> {
    if bytes.len() < 64 || bytes.get(0..4)? != b"\x7fELF" {
        return None;
    }
    // 仅支持 64-bit 小端（ELFCLASS64 = 2, ELFDATA2LSB = 1）
    if bytes.get(4)? != &2 || bytes.get(5)? != &1 {
        return None;
    }
    let shoff = le_u64(bytes, 0x28)? as usize;
    let shentsize = le_u16(bytes, 0x3A)? as usize;
    let shnum = le_u16(bytes, 0x3C)? as usize;
    if shoff == 0 || shnum == 0 || shentsize < 64 {
        return None;
    }

    let mut out = BTreeSet::new();
    for idx in 0..shnum {
        let base = shoff.checked_add(idx.checked_mul(shentsize)?)?;
        // SHT_DYNSYM = 11
        if le_u32(bytes, base + 4)? != 11 {
            continue;
        }
        let sym_off = le_u64(bytes, base + 24)? as usize;
        let sym_size = le_u64(bytes, base + 32)? as usize;
        let str_index = le_u32(bytes, base + 40)? as usize;
        let sym_entsize = le_u64(bytes, base + 56)? as usize;
        if sym_entsize < 24 {
            continue;
        }

        let str_hdr = shoff.checked_add(str_index.checked_mul(shentsize)?)?;
        let str_off = le_u64(bytes, str_hdr + 24)? as usize;
        let str_size = le_u64(bytes, str_hdr + 32)? as usize;

        let count = sym_size / sym_entsize;
        for sym_idx in 0..count {
            let sym = sym_off.checked_add(sym_idx.checked_mul(sym_entsize)?)?;
            let st_name = le_u32(bytes, sym)? as usize;
            let st_shndx = le_u16(bytes, sym + 6)?;
            // SHN_UNDEF = 0
            if st_shndx != 0 || st_name == 0 || st_name >= str_size {
                continue;
            }
            if let Some(name) = cstr_at(bytes, str_off + st_name)
                && !name.is_empty()
            {
                out.insert(name);
            }
        }
    }
    Some(out)
}

/// 解析 PE（PE32 / PE32+）的导入目录，返回所有按名导入的符号
fn pe_imported_symbols(bytes: &[u8]) -> Option<BTreeSet<String>> {
    if bytes.len() < 0x40 || bytes.get(0..2)? != b"MZ" {
        return None;
    }
    let pe = le_u32(bytes, 0x3C)? as usize;
    if bytes.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let coff = pe + 4;
    let num_sections = le_u16(bytes, coff + 2)? as usize;
    let size_opt = le_u16(bytes, coff + 16)? as usize;
    let opt = coff + 20;
    let magic = le_u16(bytes, opt)?;
    let (is_pe64, dir_off) = match magic {
        0x20b => (true, opt + 112),
        0x10b => (false, opt + 96),
        _ => return None,
    };

    // DataDirectory[1] = Import Table
    let import_rva = le_u32(bytes, dir_off + 8)? as usize;
    let import_size = le_u32(bytes, dir_off + 12)? as usize;
    if import_rva == 0 || import_size == 0 {
        return Some(BTreeSet::new());
    }

    // RVA -> 文件偏移映射
    let sections_off = opt + size_opt;
    let mut sections: Vec<(usize, usize, usize, usize)> = Vec::with_capacity(num_sections);
    for idx in 0..num_sections {
        let sec = sections_off.checked_add(idx.checked_mul(40)?)?;
        let virtual_size = le_u32(bytes, sec + 8)? as usize;
        let virtual_addr = le_u32(bytes, sec + 12)? as usize;
        let raw_size = le_u32(bytes, sec + 16)? as usize;
        let raw_ptr = le_u32(bytes, sec + 20)? as usize;
        sections.push((virtual_addr, virtual_size, raw_size, raw_ptr));
    }
    // 先按节虚拟范围定位，再要求目标落在该节的原始数据范围内：当
    // `virtual_size > raw_size` 时，尾部零填充区（如 .bss）在文件中不存在，
    // 不能按 `raw_ptr + delta` 读取，否则会串到下一节的字节。
    let rva_to_off = |rva: usize| -> Option<usize> {
        let (va, _, raw_size, raw_ptr) =
            sections.iter().find(|(va, virtual_size, raw_size, _)| {
                let size = (*virtual_size).max(*raw_size);
                rva >= *va && rva < va.saturating_add(size)
            })?;
        let delta = rva - *va;
        if *raw_ptr == 0 || delta >= *raw_size {
            return None;
        }
        raw_ptr.checked_add(delta)
    };

    let mut out = BTreeSet::new();
    let mut desc = rva_to_off(import_rva)?;
    loop {
        let orig_first_thunk = le_u32(bytes, desc)? as usize;
        let name_rva = le_u32(bytes, desc + 12)? as usize;
        let first_thunk = le_u32(bytes, desc + 16)? as usize;
        if orig_first_thunk == 0 && name_rva == 0 && first_thunk == 0 {
            break;
        }

        let thunk_rva = if orig_first_thunk != 0 {
            orig_first_thunk
        } else {
            first_thunk
        };
        if thunk_rva != 0 {
            let mut thunk = rva_to_off(thunk_rva)?;
            loop {
                let entry = if is_pe64 {
                    le_u64(bytes, thunk)?
                } else {
                    le_u32(bytes, thunk)? as u64
                };
                if entry == 0 {
                    break;
                }
                let ordinal_flag = if is_pe64 { 1u64 << 63 } else { 1u64 << 31 };
                if entry & ordinal_flag == 0 {
                    // 非序号导入：低 31 位才是 IMAGE_IMPORT_BY_NAME 的 RVA。
                    let name_rva = (entry & 0x7fff_ffff) as usize;
                    if let Some(by_name) = rva_to_off(name_rva)
                        // IMAGE_IMPORT_BY_NAME: Hint(u16) + Name
                        && let Some(name) = cstr_at(bytes, by_name + 2)
                        && !name.is_empty()
                    {
                        out.insert(name);
                    }
                }
                thunk += if is_pe64 { 8 } else { 4 };
            }
        }
        desc += 20;
    }
    Some(out)
}

/// 判断文件是否为 Mach-O（含 fat / universal 二进制）。
fn is_macho(bytes: &[u8]) -> bool {
    let Some(magic) = bytes.get(0..4) else {
        return false;
    };
    matches!(
        magic,
        [0xfe, 0xed, 0xfa, 0xce]
            | [0xce, 0xfa, 0xed, 0xfe]
            | [0xfe, 0xed, 0xfa, 0xcf]
            | [0xcf, 0xfa, 0xed, 0xfe]
            | [0xca, 0xfe, 0xba, 0xbe]
            | [0xbe, 0xba, 0xfe, 0xca]
            | [0xca, 0xfe, 0xba, 0xbf]
            | [0xbf, 0xba, 0xfe, 0xca]
    )
}

/// 借助外部 `nm` 兜底（主要覆盖 macOS Mach-O）。
///
/// `strip_leading_underscore` 用于归一化 Mach-O 的 C 符号前缀（如 `_printf`
/// → `printf`），使符号断言可与 ELF / PE 共用。
fn symbols_via_nm(path: &Path, strip_leading_underscore: bool) -> Option<BTreeSet<String>> {
    // `-gU` 在 BSD / macOS 上只列「已定义」的外部符号，不能作为未定义符号兜底，
    // 因此仅保留明确表示 undefined-only 的调用形式。
    for args in [vec!["-D", "--undefined-only"], vec!["-u"]] {
        let Ok(output) = Command::new("nm").args(&args).arg(path).output() else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut set = BTreeSet::new();
        for line in text.lines() {
            let Some(raw_name) = line.split_whitespace().next_back() else {
                continue;
            };
            if raw_name.is_empty() {
                continue;
            }
            let name = if strip_leading_underscore {
                raw_name.strip_prefix('_').unwrap_or(raw_name)
            } else {
                raw_name
            };
            set.insert(name.to_owned());
        }
        // 成功的 `nm` 调用即使输出为空，也代表「没有未定义符号」。
        return Some(set);
    }
    None
}

/// 读取二进制的未定义动态符号集合（ELF / PE 原生解析，Mach-O 走 `nm` 兜底）
pub fn undefined_dynamic_symbols(path: &Path) -> BTreeSet<String> {
    let bytes = fs::read(path).unwrap_or_else(|err| panic!("读取 {} 失败: {err}", path.display()));
    if let Some(set) = elf_undefined_dynamic_symbols(&bytes) {
        return set;
    }
    if let Some(set) = pe_imported_symbols(&bytes) {
        return set;
    }
    if let Some(set) = symbols_via_nm(path, is_macho(&bytes)) {
        return set;
    }
    panic!(
        "无法解析 {} 的动态未定义符号表（ELF / PE / nm 均失败）",
        path.display()
    );
}
