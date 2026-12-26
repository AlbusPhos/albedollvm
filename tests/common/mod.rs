// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/common/mod.rs

//! 测试公共 harness：插件构建、`opt` IR 用例运行、Cargo e2e / 压测 / 交叉产物执行、
//! 符号解析与工具链探测；测试用例通过 `#[path = "../../common/mod.rs"]` 复用。

// 各单测试 crate 只使用本 harness 的子集，未用项不应产生告警。
#![allow(dead_code)]

use llvm_pass::LLVM_VERSION_MAJOR;
use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const OPT_TIMEOUT: Duration = Duration::from_secs(300);
const CARGO_BUILD_TIMEOUT: Duration = Duration::from_secs(1800);
const CARGO_CLEAN_TIMEOUT: Duration = Duration::from_secs(300);
const OUTPUT_TAIL_BYTES: usize = 8 * 1024;
const ENCODED_RUSTFLAGS_SEPARATOR: char = '\x1f';
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

static PLUGIN_DYLIB_PATH: LazyLock<PathBuf> = LazyLock::new(|| {
    let root = manifest_dir();
    let target_dir = root.join(format!("target/test-plugin-llvm{LLVM_VERSION_MAJOR}"));

    // 原生 Windows 的加载型测试会在 assert_loading_supported 提前失败，不会执行到此；
    // Windows 分支仅与 CI 的 llvm*-link 编译覆盖保持一致，不代表插件可在原生 Windows 加载。
    // 其余平台保持 no-llvm-linking，由宿主 opt / rustc 提供 LLVM 符号。
    let llvm_feature = if cfg!(windows) {
        format!("llvm{LLVM_VERSION_MAJOR}-link")
    } else {
        format!("llvm{LLVM_VERSION_MAJOR}")
    };
    let mut build_cmd = Command::new(env!("CARGO"));
    build_cmd
        .args([
            "build",
            "--release",
            "--lib",
            "--locked",
            "--no-default-features",
            "--features",
            &llvm_feature,
        ])
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target_dir);
    let output = match execute_checked(&mut build_cmd, CARGO_BUILD_TIMEOUT, "cargo build (plugin)")
    {
        Ok(output) => output,
        Err(err) => panic!("Failed to build albedollvm plugin: {err}"),
    };
    assert!(
        output.status.success(),
        "Failed to build albedollvm plugin\n{}",
        render_tail(&output.stdout, &output.stderr)
    );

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

/// Linux / macOS 交叉编译 Windows 测试使用的目标三元组。
pub const WINDOWS_GNU_TARGET: &str = "x86_64-pc-windows-gnu";

/// 各 Pass 共用的独立压测样例工程（`tests/samples/stress_cargo`）。
pub fn stress_sample() -> PathBuf {
    manifest_dir().join("tests/samples/stress_cargo")
}

pub const STRESS_SAMPLE_PACKAGE: &str = "stress_cargo";

/// 压测样例 profile：`opt-level = 3` + fat LTO + 单 CGU + unwind。
pub const STRESS_SAMPLE_PROFILE: &str = "gate";

/// 压测样例单次运行超时。
pub const STRESS_SAMPLE_TIMEOUT: Duration = Duration::from_secs(600);

/// 某个 Pass 的 `-nostartfiles` Cargo 端到端 demo 工程目录。
pub fn cargo_demo_nostartfiles(pass: &str) -> PathBuf {
    pass_dir(pass).join("demo_cargo_nostartfiles")
}

/// 宿主默认目标三元组。
///
/// 优先读取 `rustc -vV` 的 `host:` 行：musl 发行版、自定义 rustc 等环境无法用
/// `cfg!` 穷举。rustc 不可用时退回按 `cfg!` 推导。
pub fn default_target() -> &'static str {
    static HOST: LazyLock<Option<String>> = LazyLock::new(|| {
        let output = Command::new("rustc").arg("-vV").output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines().find_map(|line| {
            let host = line.strip_prefix("host: ")?.trim();
            (!host.is_empty() && !host.chars().any(char::is_whitespace)).then(|| host.to_owned())
        })
    });
    HOST.as_deref().unwrap_or_else(fallback_target)
}

/// `rustc` 不可用时按编译期 `cfg!` 推导宿主三元组（仅作兜底）。
fn fallback_target() -> &'static str {
    if cfg!(target_os = "windows") {
        // Windows 宿主默认使用 rustup MSVC 工具链；GNU 交叉目标由 WINDOWS_GNU_TARGET 显式指定。
        if cfg!(target_arch = "aarch64") {
            "aarch64-pc-windows-msvc"
        } else {
            "x86_64-pc-windows-msvc"
        }
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "aarch64-apple-darwin"
        } else {
            "x86_64-apple-darwin"
        }
    } else if cfg!(target_os = "linux") {
        if cfg!(target_arch = "x86_64") {
            "x86_64-unknown-linux-gnu"
        } else if cfg!(target_arch = "aarch64") {
            "aarch64-unknown-linux-gnu"
        } else if cfg!(target_arch = "x86") {
            "i686-unknown-linux-gnu"
        } else if cfg!(target_arch = "riscv64") {
            "riscv64gc-unknown-linux-gnu"
        } else if cfg!(target_arch = "powerpc64") {
            if cfg!(target_endian = "little") {
                "powerpc64le-unknown-linux-gnu"
            } else {
                "powerpc64-unknown-linux-gnu"
            }
        } else if cfg!(target_arch = "s390x") {
            "s390x-unknown-linux-gnu"
        } else if cfg!(target_arch = "loongarch64") {
            "loongarch64-unknown-linux-gnu"
        } else if cfg!(target_arch = "arm") {
            "armv7-unknown-linux-gnueabihf"
        } else {
            panic!("不支持的 Linux 宿主架构，无法推导默认测试目标三元组")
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

/// 从测试 TOML 中提取显式声明的 `[rust_toolchain].target`。
fn declared_rust_toolchain_target(content: &str) -> Option<String> {
    let config: toml::Value = toml::from_str(content).ok()?;
    let target = config
        .get("rust_toolchain")?
        .get("target")?
        .as_str()?
        .trim();
    (!target.is_empty()).then(|| target.to_owned())
}

/// 获取插件 dylib；整个测试生命周期只构建一次。
///
/// 原生 Windows 无法加载插件（见 [`assert_loading_supported`]），会在此快速失败。
pub fn get_plugin_dylib() -> &'static Path {
    assert_loading_supported();
    &PLUGIN_DYLIB_PATH
}

/// 加载型测试的平台门控。
///
/// 原生 Windows 无法加载插件：不链接 LLVM 时 Windows 无未解析符号解析机制，
/// LLVM 符号无法解析；静态链接 LLVM 时插件内的副本与宿主 rustc / opt 的 LLVM
/// 构成双实例，加载后会堆损坏。原生 Windows 只支持 `cargo test --lib`，
/// 加载型测试须在 Linux / macOS（交叉或 Wine）或 WSL2（设置 `OLLVM_TEST_WSL2`，
/// 通常为 `1`）中运行。
fn assert_loading_supported() {
    if cfg!(windows) && !cfg!(albedollvm_wsl2) {
        panic!(
            "原生 Windows 不支持加载 LLVM 插件的测试（不链接 LLVM 时符号无法解析；\
             静态链接 LLVM 时与宿主 rustc/opt 双实例会堆损坏）；\
             请运行 `cargo test --lib`，或在 WSL2 中设置 OLLVM_TEST_WSL2（通常为 1）后运行，\
             或改用 Linux / macOS 的交叉编译测试。"
        );
    }
}

enum ExecFailure {
    Spawn(std::io::Error),
    Wait {
        error: std::io::Error,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    Timeout {
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
}

fn read_pipe<R: Read + Send + 'static>(
    reader: Option<R>,
) -> (Receiver<Vec<u8>>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        if let Some(mut reader) = reader {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(read) => {
                        if tx.send(buf[..read].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        }
    });
    (rx, handle)
}

fn drain_pipe(rx: &Receiver<Vec<u8>>, out: &mut Vec<u8>, open: &mut bool) {
    while *open {
        match rx.try_recv() {
            Ok(chunk) => out.extend_from_slice(&chunk),
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => *open = false,
        }
    }
}

/// 执行命令并收集输出；超时后强制终止子进程并返回已捕获输出。
fn execute_with_timeout(command: &mut Command, timeout: Duration) -> Result<Output, ExecFailure> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(ExecFailure::Spawn)?;
    let (stdout_rx, stdout_thread) = read_pipe(child.stdout.take());
    let (stderr_rx, stderr_thread) = read_pipe(child.stderr.take());
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut stdout_open = true;
    let mut stderr_open = true;

    let deadline = Instant::now() + timeout;
    let mut poll_interval = Duration::from_millis(1);
    let mut status = None;
    let mut wait_error = None;
    let mut timed_out = false;

    while status.is_none() {
        drain_pipe(&stdout_rx, &mut stdout, &mut stdout_open);
        drain_pipe(&stderr_rx, &mut stderr, &mut stderr_open);
        match child.try_wait() {
            Ok(Some(exit_status)) => {
                status = Some(exit_status);
                break;
            }
            Ok(None) => {}
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                wait_error = Some(err);
                break;
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            timed_out = true;
            break;
        }
        thread::sleep(poll_interval);
        poll_interval = (poll_interval * 2).min(Duration::from_millis(50));
    }

    // 进程退出/被终止后给读取线程一个有界排空窗口；若有后代进程仍持有管道写端，
    // 不无限等待，避免测试永久卡死。
    let drain_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        drain_pipe(&stdout_rx, &mut stdout, &mut stdout_open);
        drain_pipe(&stderr_rx, &mut stderr, &mut stderr_open);
        if (!stdout_open && !stderr_open) || Instant::now() >= drain_deadline {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    // 管道已关闭的读取线程必然已结束，可以安全 join；仍打开的线程可能被后代进程
    // 持有的写端阻塞，直接分离以免卡死测试。
    if !stdout_open {
        let _ = stdout_thread.join();
    }
    if !stderr_open {
        let _ = stderr_thread.join();
    }

    if timed_out {
        return Err(ExecFailure::Timeout { stdout, stderr });
    }
    if let Some(error) = wait_error {
        return Err(ExecFailure::Wait {
            error,
            stdout,
            stderr,
        });
    }
    Ok(Output {
        status: status.expect("子进程已退出或已记录等待错误"),
        stdout,
        stderr,
    })
}

fn render_tail(stdout: &[u8], stderr: &[u8]) -> String {
    let tail = |bytes: &[u8]| {
        let start = bytes.len().saturating_sub(OUTPUT_TAIL_BYTES);
        String::from_utf8_lossy(&bytes[start..]).into_owned()
    };
    format!(
        "--- stdout (tail) ---\n{}\n--- stderr (tail) ---\n{}",
        tail(stdout),
        tail(stderr)
    )
}

fn execute_checked(command: &mut Command, timeout: Duration, what: &str) -> Result<Output, String> {
    match execute_with_timeout(command, timeout) {
        Ok(output) => Ok(output),
        Err(ExecFailure::Spawn(err)) => Err(format!("Failed to execute {what}: {err}")),
        Err(ExecFailure::Wait {
            error,
            stdout,
            stderr,
        }) => Err(format!(
            "等待 {what} 失败: {error}\n{}",
            render_tail(&stdout, &stderr)
        )),
        Err(ExecFailure::Timeout { stdout, stderr }) => Err(format!(
            "{what} 超过 {} 秒未结束，已强制终止\n{}",
            timeout.as_secs(),
            render_tail(&stdout, &stderr)
        )),
    }
}

fn fnv1a_64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn config_stamp_hash(fields: &[(&str, &[u8])]) -> String {
    let mut hash = FNV_OFFSET_BASIS;
    for &(key, value) in fields {
        hash = fnv1a_64_update(hash, key.as_bytes());
        hash = fnv1a_64_update(hash, &(value.len() as u64).to_le_bytes());
        hash = fnv1a_64_update(hash, value);
    }
    format!("{hash:016x}")
}

fn host_rustflags() -> Vec<String> {
    if let Some(encoded) = env::var_os("CARGO_ENCODED_RUSTFLAGS") {
        let encoded = encoded.to_string_lossy();
        if encoded.is_empty() {
            return Vec::new();
        }
        return encoded
            .split(ENCODED_RUSTFLAGS_SEPARATOR)
            .map(str::to_owned)
            .collect();
    }
    env::var("RUSTFLAGS")
        .map(|flags| flags.split_whitespace().map(str::to_owned).collect())
        .unwrap_or_default()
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
    let expanded_toml = expand_test_toml(toml_content);
    let has_declared_target = declared_rust_toolchain_target(&expanded_toml).is_some();
    fs::write(&cfg_file, &expanded_toml).expect("write temp config");

    let mut command = Command::new(&opt_bin);
    command
        .env("OLLVM_CONFIG", &cfg_file)
        .env(
            "OLLVM_LOG_LEVEL",
            env::var("OLLVM_LOG_LEVEL").unwrap_or("DEBUG".to_string()),
        )
        .env("OLLVM_LOG_COLOR", "always")
        .arg(format!("-load-pass-plugin={}", plugin.display()))
        .arg(format!("-passes={passes}"))
        .arg("-S")
        .arg("-o")
        .arg(&out_ir_file)
        .arg(&ir_file);
    if has_declared_target {
        // 用例显式声明的目标优先于宿主全局覆盖（CI 为 lib/端到端测试设置
        // OLLVM_TEST_TARGET，不能让它改变 IR 用例声明的 rs2ir 编译目标）。
        command.env_remove("OLLVM_TEST_TARGET");
    }
    let result = execute_checked(&mut command, OPT_TIMEOUT, &opt_bin);
    let _ = fs::remove_file(&cfg_file);
    let output = match result {
        Ok(output) => output,
        Err(err) => {
            let _ = fs::remove_file(&out_ir_file);
            panic!("`{opt_bin}` failed:\n{err}");
        }
    };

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
    /// 按空白拆分后追加的 rustflags / 编译参数
    pub extra_rustflags: &'a str,
    /// 传给 `cargo build --features` 的 feature 列表
    pub cargo_features: &'a [&'a str],
    /// 是否传入 `--no-default-features`
    pub no_default_features: bool,
    /// 是否强制启用 `-Z build-std`（零导入等需要插件改写 std CGU 的用例）
    pub force_build_std: bool,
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
    /// 按空白拆分后追加的 rustflags / 编译参数
    pub extra_rustflags: &'a str,
    /// 传给 `cargo build --features` 的 feature 列表
    pub cargo_features: &'a [&'a str],
    /// 是否传入 `--no-default-features`（关闭依赖 panic / unwind 的探测项）
    pub no_default_features: bool,
    /// 是否强制启用 `-Z build-std`（零导入等需要插件改写 std CGU 的用例）
    pub force_build_std: bool,
    /// 目标三元组；`None` 时回退到 `OLLVM_TEST_TARGET` 环境变量或 `default_target()`。
    /// 交叉编译时传入例如 `Some("x86_64-pc-windows-gnu")`。
    pub target: Option<&'a str>,
}

/// 使用指定 Pass 的 `demo_cargo`、passes 和可选的自定义 TOML 配置编译真实工程，
/// 返回编译后的二进制路径。
pub fn build_demo(pass: &str, suite_tag: &str, passes: &str, custom_toml: Option<&str>) -> PathBuf {
    build_demo_for_target(pass, suite_tag, passes, custom_toml, None)
}

/// 与 [`build_demo`] 相同，但显式指定目标三元组（用于交叉编译测试）。
pub fn build_demo_for_target(
    pass: &str,
    suite_tag: &str,
    passes: &str,
    custom_toml: Option<&str>,
    target: Option<&str>,
) -> PathBuf {
    build_demo_with(CargoBuildOptions {
        project_dir: cargo_demo(pass),
        package: "demo",
        profile: "release",
        suite_tag,
        passes,
        custom_toml,
        target,
        extra_rustflags: "",
        cargo_features: &[],
        no_default_features: false,
        force_build_std: false,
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
        target: opts.target,
        suite_tag: opts.suite_tag,
        passes: opts.passes,
        custom_toml: opts.custom_toml,
        extra_rustflags: opts.extra_rustflags,
        cargo_features: opts.cargo_features,
        no_default_features: opts.no_default_features,
        force_build_std: opts.force_build_std,
    })
}

/// 可指定工程、追加 rustflags / cargo features 的端到端构建入口。
pub fn build_demo_with(opts: CargoBuildOptions<'_>) -> PathBuf {
    build_cargo_project(opts)
}

/// 使用匹配的工具链编译任意测试工程，返回产物二进制路径。
///
/// `-Z build-std` 在目标标准库未安装、`force_build_std` 选项或
/// `OLLVM_TEST_FORCE_BUILD_STD` 强制时启用。插件 mtime、`CACHEDIR.TAG` 缺失或
/// `.config_stamp`（构建参数 / 配置内容）变化时会重建整个 target 目录。
/// `target` 未设置时回退 `OLLVM_TEST_TARGET`（原样传给 Cargo `--target`，需为合法三元组）
/// 或 `default_target()`。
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
        force_build_std,
    } = opts;
    let root = manifest_dir();
    let target = target.map(ToOwned::to_owned).unwrap_or_else(|| {
        env::var("OLLVM_TEST_TARGET").unwrap_or_else(|_| default_target().to_string())
    });
    // `-Z build-std` 需要 rust-src；仅在目标 std 缺失、显式强制或单个用例要求时启用。
    let force_build_std = force_build_std
        || env::var("OLLVM_TEST_FORCE_BUILD_STD")
            .is_ok_and(|value| !value.is_empty() && value != "0");
    let use_build_std =
        force_build_std || !toolchain::target_std_installed(test_toolchain(), &target);
    let toolchain_name = if use_build_std {
        test_toolchain_for_build_std()
    } else {
        test_toolchain()
    };
    let toolchain = format!("+{toolchain_name}");
    let plugin = get_plugin_dylib();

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

    let (cfg_path, config_kind, config_bytes) = match custom_toml {
        Some(content) => {
            let expanded = expand_test_toml(content);
            let p = temp_file(suite_tag, "toml");
            fs::write(&p, expanded.as_bytes()).expect("write custom toml");
            (p, "inline", expanded.into_bytes())
        }
        None => {
            let root_cfg = root.join("ollvm.toml");
            let content = fs::read(&root_cfg).unwrap_or_default();
            (root_cfg, "root", content)
        }
    };

    // 交叉编译时按 target triple 判断，而不是宿主 OS。
    let mut rustflags = host_rustflags();
    rustflags.push("-Z".to_owned());
    rustflags.push(format!("llvm-plugins={}", plugin.display()));
    rustflags.push("-C".to_owned());
    rustflags.push(format!("passes={passes}"));
    if target.contains("windows") {
        rustflags.push("-C".to_owned());
        rustflags.push("target-feature=+crt-static".to_owned());
    }
    rustflags.extend(extra_rustflags.split_whitespace().map(str::to_owned));
    let encoded_rustflags = rustflags.join("\x1f");

    let features_joined = cargo_features.join(",");
    let no_default_features_flag: &[u8] = if no_default_features { b"1" } else { b"0" };
    let force_build_std_flag: &[u8] = if force_build_std { b"1" } else { b"0" };
    let config_stamp = config_stamp_hash(&[
        ("profile", profile.as_bytes()),
        ("passes", passes.as_bytes()),
        ("target", target.as_bytes()),
        ("rustflags", encoded_rustflags.as_bytes()),
        ("cargo_features", features_joined.as_bytes()),
        ("no_default_features", no_default_features_flag),
        ("force_build_std", force_build_std_flag),
        ("config_kind", config_kind.as_bytes()),
        ("config", config_bytes.as_slice()),
    ]);

    let stamp_file = target_dir.join(".plugin_stamp");
    let config_stamp_file = target_dir.join(".config_stamp");
    let plugin_mtime = fs::metadata(plugin).and_then(|m| m.modified()).ok();
    let stamp_mtime = fs::metadata(&stamp_file).and_then(|m| m.modified()).ok();
    let config_stamp_matches = fs::read_to_string(&config_stamp_file)
        .is_ok_and(|saved| saved.trim() == config_stamp.as_str());

    let target_dir_ready = target_dir.join("CACHEDIR.TAG").is_file();
    if plugin_mtime != stamp_mtime || !config_stamp_matches || !target_dir_ready {
        let _ = fs::remove_dir_all(&target_dir);
        fs::create_dir_all(&target_dir).expect("create target_dir");
    } else {
        let mut clean_cmd = Command::new("cargo");
        clean_cmd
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
            .current_dir(&project_dir);
        if let Err(err) = execute_checked(&mut clean_cmd, CARGO_CLEAN_TIMEOUT, "cargo clean") {
            panic!(
                "Failed to clean {package} in {}: {err}",
                project_dir.display()
            );
        }
    }

    let mut build_cmd = Command::new("cargo");
    build_cmd.args([toolchain.as_str(), "build"]);
    if use_build_std {
        build_cmd.args(["-Z", "build-std=std,panic_abort,core,alloc"]);
    }
    build_cmd.args(["--locked", "--profile", profile, "--target", &target]);
    if !cargo_features.is_empty() {
        build_cmd.arg("--features").arg(&features_joined);
    }
    if no_default_features {
        build_cmd.arg("--no-default-features");
    }
    build_cmd
        .arg("--target-dir")
        .arg(&target_dir)
        .current_dir(&project_dir)
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTFLAGS")
        .env("CARGO_ENCODED_RUSTFLAGS", &encoded_rustflags)
        .env("RUSTC_BOOTSTRAP", "1")
        // 让 rs2ir 编译运行期桩时使用与本次 Cargo 构建一致的目标三元组。
        .env("OLLVM_TEST_TARGET", &target)
        .env("OLLVM_CONFIG", &cfg_path)
        .env(
            "OLLVM_LOG_LEVEL",
            env::var("OLLVM_LOG_LEVEL").unwrap_or("DEBUG".to_string()),
        )
        .env("OLLVM_LOG_COLOR", "always");
    let build_result = execute_checked(&mut build_cmd, CARGO_BUILD_TIMEOUT, "cargo build");
    let build_succeeded = build_result
        .as_ref()
        .is_ok_and(|output| output.status.success());

    if build_succeeded {
        if let Some(mtime) = plugin_mtime
            && let Ok(f) = fs::File::create(&stamp_file)
        {
            let _ = f.set_modified(mtime);
        }
        let _ = fs::write(&config_stamp_file, config_stamp.as_bytes());
    }

    if custom_toml.is_some() {
        let _ = fs::remove_file(&cfg_path);
    }

    match build_result {
        Ok(output) => assert!(
            output.status.success(),
            "Building {} at {} with passes={passes} failed\n{}",
            package,
            project_dir.display(),
            render_tail(&output.stdout, &output.stderr)
        ),
        Err(err) => panic!(
            "Building {} at {} with passes={passes} failed: {err}",
            package,
            project_dir.display()
        ),
    }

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

/// 非 Windows 宿主运行 PE 产物所需的 Wine 程序（`wine`、`wine64` 或 `wine64-stable`）。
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

/// 非 Windows 宿主运行 PE 产物时选择执行方式。
#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowsRunner {
    /// 通过 Wine 运行（Linux / macOS CI 默认）。
    Wine,
    /// WSL2 下通过 interop 交给真实 Windows 运行。
    Interop,
}

/// 读取 `OLLVM_TEST_WINDOWS_RUNNER`；未设置时保持 Wine。
fn windows_runner() -> WindowsRunner {
    match env::var("OLLVM_TEST_WINDOWS_RUNNER") {
        Err(_) => WindowsRunner::Wine,
        Ok(value) if value == "wine" => WindowsRunner::Wine,
        Ok(value) if value == "interop" => WindowsRunner::Interop,
        Ok(value) => panic!("未知的 OLLVM_TEST_WINDOWS_RUNNER={value:?}，可选值: wine / interop"),
    }
}

/// 当前进程是否运行在 WSL 中；仅 interop runner 会用到。
fn is_wsl() -> bool {
    env::var_os("WSL_DISTRO_NAME").is_some()
        || env::var_os("WSL_INTEROP").is_some()
        || Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists()
}

/// 把 WSL 路径转换为 Windows 路径（依赖 `wslpath -w`）。
fn windows_path(path: &Path) -> String {
    let output = Command::new("wslpath")
        .arg("-w")
        .arg(path)
        .output()
        .unwrap_or_else(|err| panic!("执行 wslpath 失败: {err}"));
    assert!(
        output.status.success(),
        "wslpath -w {} 失败: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// 为 `cmd.exe` 命令行拼接单个参数；仅覆盖测试实际使用的简单参数。
fn quote_cmd_arg(arg: &str) -> String {
    let simple = !arg.is_empty()
        && arg.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'\\' | b'=')
        });
    if simple {
        arg.to_owned()
    } else {
        format!("\"{}\"", arg.replace('"', "\\\""))
    }
}

/// WSL2 interop 运行 Windows GNU 产物时可能缺失的 MinGW 运行库。
const MINGW_RUNTIME_DLLS: &[&str] = &[
    "libstdc++-6.dll",
    "libgcc_s_seh-1.dll",
    "libwinpthread-1.dll",
    "libatomic-1.dll",
];

/// 把 MinGW 运行库复制到产物目录。
///
/// 真实 Windows 不保证安装 MinGW；通过交叉编译器查询实际路径，
/// 避免硬编码 GCC 版本目录。编译器不可用时静默跳过。
fn stage_mingw_runtime(dir: &Path) {
    let compiler =
        env::var("OLLVM_TEST_MINGW_CXX").unwrap_or_else(|_| "x86_64-w64-mingw32-g++".to_owned());
    for dll in MINGW_RUNTIME_DLLS {
        let Ok(output) = Command::new(&compiler)
            .arg(format!("-print-file-name={dll}"))
            .output()
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        if path.is_absolute() && path.is_file() {
            let _ = fs::copy(&path, dir.join(dll));
        }
    }
}

/// 在 WSL2 下把 PE 产物交给真实 Windows 执行。
///
/// 产物先复制到 Windows 可见的 stage 目录，再由 `cmd.exe` 运行并把
/// stdout / stderr 重定向到文件；这样绕开 WSL interop 管道 EOF 与
/// 路径（`\\wsl.localhost\...`）的已知问题。
fn run_windows_interop(bin: &Path, args: &[&str], timeout: Duration) -> Result<Output, String> {
    assert!(
        is_wsl(),
        "OLLVM_TEST_WINDOWS_RUNNER=interop 只能在 WSL 中使用"
    );
    let stage = env::var_os("OLLVM_TEST_WINDOWS_STAGE_DIR")
        .map(PathBuf::from)
        .expect(
            "OLLVM_TEST_WINDOWS_RUNNER=interop 需要 OLLVM_TEST_WINDOWS_STAGE_DIR 指向 Windows 可见目录",
        );
    fs::create_dir_all(&stage)
        .unwrap_or_else(|err| panic!("无法创建 stage 目录 {}: {err}", stage.display()));

    let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let stem = format!(
        "{}-{}-{id}",
        bin.file_stem().and_then(|s| s.to_str()).unwrap_or("probe"),
        std::process::id()
    );
    let run_dir = stage.join(&stem);
    fs::create_dir_all(&run_dir)
        .unwrap_or_else(|err| panic!("无法创建 {}: {err}", run_dir.display()));
    let exe = run_dir.join(format!("{stem}.exe"));
    let script_path = run_dir.join(format!("{stem}.cmd"));
    let out_path = run_dir.join(format!("{stem}.stdout"));
    let err_path = run_dir.join(format!("{stem}.stderr"));
    fs::copy(bin, &exe)
        .unwrap_or_else(|err| panic!("复制 {} 到 {} 失败: {err}", bin.display(), exe.display()));
    stage_mingw_runtime(&run_dir);

    // 通过批处理文件执行，避免 `cmd /C` 对“以引号开头”的命令行做引号剥离，
    // 也避免 WSL interop 重新拼接 argv 时破坏内部引号。
    let mut script = String::from("@echo off\r\n");
    script.push_str(&format!("\"{}\"", windows_path(&exe)));
    for arg in args {
        script.push(' ');
        script.push_str(&quote_cmd_arg(arg));
    }
    script.push_str(&format!(
        " > \"{}\" 2> \"{}\"\r\n",
        windows_path(&out_path),
        windows_path(&err_path)
    ));
    script.push_str("exit /b %ERRORLEVEL%\r\n");
    fs::write(&script_path, script)
        .unwrap_or_else(|err| panic!("写入 {} 失败: {err}", script_path.display()));

    let win_script = windows_path(&script_path);
    assert!(
        !win_script.chars().any(char::is_whitespace),
        "interop stage 路径不能包含空白字符（cmd /C 的引号会被 WSL 重新转义）: {win_script:?}"
    );
    let mut command = Command::new("cmd.exe");
    command.arg("/C").arg(&win_script).current_dir(&run_dir);
    let result = execute_with_timeout(&mut command, timeout);

    let cleanup = || {
        let _ = fs::remove_dir_all(&run_dir);
    };

    let output = match result {
        Ok(output) => output,
        Err(ExecFailure::Spawn(err)) => {
            cleanup();
            panic!("无法启动 cmd.exe: {err}");
        }
        Err(ExecFailure::Wait {
            error,
            stdout,
            stderr,
        }) => {
            cleanup();
            return Err(format!("{error}\n{}", render_output(&stdout, &stderr)));
        }
        Err(ExecFailure::Timeout { stdout, stderr }) => {
            // cmd.exe 已被终止；按唯一映像名清理仍在运行的 Windows 子进程。
            let _ = Command::new("taskkill")
                .args(["/IM", &format!("{stem}.exe"), "/T", "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            cleanup();
            return Err(format!(
                "超过 {} 秒未结束，已强制终止\n{}",
                timeout.as_secs(),
                render_output(&stdout, &stderr)
            ));
        }
    };

    let mut stdout = fs::read(&out_path).unwrap_or_default();
    let mut stderr = fs::read(&err_path).unwrap_or_default();
    // cmd.exe 自身的错误（例如无法启动 exe）也并入诊断输出。
    stdout.extend_from_slice(&output.stdout);
    stderr.extend_from_slice(&output.stderr);
    cleanup();
    Ok(Output {
        status: output.status,
        stdout,
        stderr,
    })
}

/// 运行一个已构建的测试二进制，超过 `timeout` 则强制终止并返回 `Err`。
///
/// 在非 Windows 宿主上遇到 `.exe` 时默认通过 Wine 运行；
/// 设置 `OLLVM_TEST_WINDOWS_RUNNER=interop` 时改由 WSL2 interop 交给真实 Windows；
/// stdout / stderr 分别由独立线程排空，避免输出填满管道导致子进程阻塞。
fn run_binary_with_timeout(bin: &Path, args: &[&str], timeout: Duration) -> Result<Output, String> {
    let windows_exe = !cfg!(windows) && is_windows_exe(bin);
    if windows_exe && windows_runner() == WindowsRunner::Interop {
        return run_windows_interop(bin, args, timeout);
    }

    let mut command = if windows_exe {
        let mut cmd = Command::new(wine_program());
        cmd.arg(bin);
        cmd.env("WINEDEBUG", "-all");
        cmd.env("WINEDLLOVERRIDES", "winedbg.exe=d;mscoree,mshtml=");
        cmd
    } else {
        Command::new(bin)
    };
    command.args(args);
    match execute_with_timeout(&mut command, timeout) {
        Ok(output) => Ok(output),
        Err(ExecFailure::Spawn(err)) => {
            panic!("无法运行 {}: {err}", bin.display());
        }
        Err(ExecFailure::Wait {
            error,
            stdout,
            stderr,
        }) => Err(format!("{error}\n{}", render_output(&stdout, &stderr))),
        Err(ExecFailure::Timeout { stdout, stderr }) => Err(format!(
            "超过 {} 秒未结束，已强制终止\n{}",
            timeout.as_secs(),
            render_output(&stdout, &stderr)
        )),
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

/// 运行 Pass 效果验证 demo（`demo`），要求它在超时前成功退出。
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

/// 收集单个 object 文件中的导入符号名；Mach-O 需去掉一个前导 `_` 归一化。
fn collect_object_imports<'data, O: object::Object<'data>>(
    file: &O,
    path: &Path,
    strip_leading_underscore: bool,
    out: &mut BTreeSet<String>,
) {
    let imports = file
        .imports()
        .unwrap_or_else(|err| panic!("解析 {} 的导入符号失败: {err}", path.display()));
    for import in imports {
        let import =
            import.unwrap_or_else(|err| panic!("解析 {} 的导入符号失败: {err}", path.display()));
        let Some(mut name) = import.name().into_name() else {
            continue;
        };
        if strip_leading_underscore {
            name = name.strip_prefix(b"_").unwrap_or(name);
        }
        if !name.is_empty() {
            out.insert(String::from_utf8_lossy(name).into_owned());
        }
    }
}

/// 读取二进制的未定义动态符号集合（ELF / PE / Mach-O，统一通过 `object` 解析）。
pub fn undefined_dynamic_symbols(path: &Path) -> BTreeSet<String> {
    use object::read::macho::{FatArch, MachOFatFile32, MachOFatFile64};

    let bytes = fs::read(path).unwrap_or_else(|err| panic!("读取 {} 失败: {err}", path.display()));
    let mut out = BTreeSet::new();

    match object::FileKind::parse(&*bytes) {
        Ok(object::FileKind::MachOFat32) => {
            let fat = MachOFatFile32::parse(&*bytes).unwrap_or_else(|err| {
                panic!("解析 {} 的 Mach-O fat 头失败: {err}", path.display())
            });
            for arch in fat.arches() {
                let data = arch.data(&*bytes).unwrap_or_else(|err| {
                    panic!("读取 {} 的 Mach-O 架构失败: {err}", path.display())
                });
                let file = object::File::parse(data).unwrap_or_else(|err| {
                    panic!("解析 {} 的 Mach-O 架构失败: {err}", path.display())
                });
                collect_object_imports(&file, path, true, &mut out);
            }
        }
        Ok(object::FileKind::MachOFat64) => {
            let fat = MachOFatFile64::parse(&*bytes).unwrap_or_else(|err| {
                panic!("解析 {} 的 Mach-O fat 头失败: {err}", path.display())
            });
            for arch in fat.arches() {
                let data = arch.data(&*bytes).unwrap_or_else(|err| {
                    panic!("读取 {} 的 Mach-O 架构失败: {err}", path.display())
                });
                let file = object::File::parse(data).unwrap_or_else(|err| {
                    panic!("解析 {} 的 Mach-O 架构失败: {err}", path.display())
                });
                collect_object_imports(&file, path, true, &mut out);
            }
        }
        kind => {
            let kind = kind
                .unwrap_or_else(|err| panic!("无法识别 {} 的二进制格式: {err}", path.display()));
            let file = object::File::parse(&*bytes).unwrap_or_else(|err| {
                panic!("解析 {} 的 {kind:?} 符号表失败: {err}", path.display())
            });
            let strip_leading_underscore = file.format() == object::BinaryFormat::MachO;
            collect_object_imports(&file, path, strip_leading_underscore, &mut out);
        }
    }

    out
}
