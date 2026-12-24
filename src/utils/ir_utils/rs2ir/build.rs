// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/ir_utils/rs2ir/build.rs

//! cargo / rustc 命令构造、带超时的子进程执行与统一的环境变量清洗。

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::TAG;
use super::project::IrProject;
use crate::pwarn;
use crate::utils::conf::rust_toolchain::{Allocator, RustToolchainConfig};

/// 外部 cargo / rustc 命令的超时阈值：release 构建与 `-Z build-std` 需要充足时间。
pub(super) const COMMAND_TIMEOUT: Duration = Duration::from_secs(600);
const POLL_INTERVAL: Duration = Duration::from_millis(20);
const READER_GRACE: Duration = Duration::from_secs(5);
const READER_TIMEOUT_GRACE: Duration = Duration::from_millis(500);
const STDERR_TAIL_CHARS: usize = 4096;

/// 临时 IR 工程的实际编译 target。
pub(super) fn effective_target(tc_cfg: &RustToolchainConfig) -> Option<String> {
    if let Some(raw) = std::env::var_os("OLLVM_TEST_TARGET") {
        match raw.to_str() {
            Some(value) => {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    if RustToolchainConfig::is_valid_target(trimmed) {
                        return Some(trimmed.to_owned());
                    }
                    pwarn!(
                        TAG,
                        "OLLVM_TEST_TARGET = '{}' 未通过目标三元组校验（拒绝路径分隔符 / `..` / 绝对路径），已忽略。",
                        value
                    );
                }
            }
            None => {
                pwarn!(TAG, "OLLVM_TEST_TARGET 不是有效 UTF-8，已忽略。");
            }
        }
    }
    tc_cfg.target().map(ToOwned::to_owned)
}

fn has_rlib(dir: &Path, prefix: &str) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        name.starts_with(prefix) && name.ends_with(".rlib")
    })
}

/// 目标工具链标准库组件是否已安装；未安装时改走 `-Z build-std`。
fn target_std_installed(tc_cfg: &RustToolchainConfig, triple: &str) -> bool {
    let mut cmd = Command::new("rustc");
    cmd.arg(tc_cfg.plus_arg())
        .args(["--print", "target-libdir", "--target", triple]);
    let output = match run_command_with_timeout(&mut cmd, COMMAND_TIMEOUT) {
        Ok(output) => output,
        Err(err) => {
            pwarn!(
                TAG,
                "探测目标 {} 标准库目录失败，回退到 -Z build-std: {}",
                triple,
                err
            );
            return false;
        }
    };
    if !output.status.success() {
        return false;
    }
    let dir_text = String::from_utf8_lossy(&output.stdout);
    let dir = PathBuf::from(dir_text.trim());
    if !(has_rlib(&dir, "libcore-") && has_rlib(&dir, "liballoc-")) {
        return false;
    }
    match tc_cfg.allocator() {
        Allocator::Std => has_rlib(&dir, "libstd-"),
        Allocator::Talc | Allocator::Libc => true,
    }
}

/// 构造将临时工程编译为 LLVM IR 的 cargo 命令。
pub(super) fn cargo_command(
    project: &IrProject,
    tc_cfg: &RustToolchainConfig,
    locked: bool,
) -> Command {
    let target = effective_target(tc_cfg);
    let needs_build_std = target
        .as_deref()
        .is_some_and(|triple| !target_std_installed(tc_cfg, triple));

    let mut cmd = Command::new("cargo");
    cmd.arg(tc_cfg.plus_arg()).arg("rustc");
    if locked {
        cmd.arg("--locked");
    }
    if needs_build_std {
        let std_crates = match tc_cfg.allocator() {
            Allocator::Std => "std,panic_abort,core,alloc",
            Allocator::Talc | Allocator::Libc => "core,alloc",
        };
        cmd.arg("-Z").arg(format!("build-std={std_crates}"));
    }
    cmd.arg("--release")
        .arg("--manifest-path")
        .arg(&project.manifest_path);
    if let Some(triple) = target.as_deref() {
        cmd.arg("--target").arg(triple);
    }
    cmd.arg("--")
        .arg(format!("--emit=llvm-ir={}", project.ll_path.display()));
    cmd.current_dir(&project.dir)
        .env("CARGO_TARGET_DIR", &project.shared_target_dir)
        .env("CARGO_INCREMENTAL", "0")
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTC")
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .env_remove("CARGO_MAKEFLAGS");
    if needs_build_std {
        cmd.env("RUSTC_BOOTSTRAP", "1");
    }
    cmd
}

type PipeReader = (thread::JoinHandle<()>, Receiver<()>);

fn spawn_pipe_reader<R: Read + Send + 'static>(
    mut reader: R,
    buffer: Arc<Mutex<Vec<u8>>>,
) -> PipeReader {
    let (done_tx, done_rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    if let Ok(mut guard) = buffer.lock() {
                        guard.extend_from_slice(&chunk[..read]);
                    }
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = done_tx.send(());
    });
    (handle, done_rx)
}

fn finish_pipe_reader(reader: Option<PipeReader>, grace: Duration) {
    let Some((handle, done_rx)) = reader else {
        return;
    };
    if done_rx.recv_timeout(grace).is_ok() {
        let _ = handle.join();
    }
    // 子进程派生的孙进程可能仍持有管道写端；超时后放弃 join，避免清理流程永久阻塞。
}

fn buffer_snapshot(buffer: &Arc<Mutex<Vec<u8>>>) -> Vec<u8> {
    buffer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn stderr_tail(buffer: &Arc<Mutex<Vec<u8>>>) -> String {
    let bytes = buffer_snapshot(buffer);
    let text = String::from_utf8_lossy(&bytes);
    let mut tail: Vec<char> = text.chars().rev().take(STDERR_TAIL_CHARS).collect();
    tail.reverse();
    tail.into_iter().collect()
}

fn command_label(cmd: &Command) -> String {
    let program = cmd.get_program().to_string_lossy();
    let args: Vec<String> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if args.is_empty() {
        program.into_owned()
    } else {
        format!("{program} {}", args.join(" "))
    }
}

/// 带超时执行命令并收集 stdout / stderr。
///
/// 管道由独立线程读取避免子进程写满缓冲区阻塞；超时后终止子进程，错误信息包含
/// stderr 尾部；正常退出时返回已捕获的 `Output` 字段（管道读取线程有 5 秒宽限，
/// 孙进程仍持有管道写端时可能提前放弃 join）。
pub(super) fn run_command_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> Result<Output, String> {
    let label = command_label(cmd);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("启动命令 `{label}` 失败: {err}"))?;
    let stdout_buf = Arc::new(Mutex::new(Vec::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::new()));
    let stdout_reader = child
        .stdout
        .take()
        .map(|pipe| spawn_pipe_reader(pipe, Arc::clone(&stdout_buf)));
    let stderr_reader = child
        .stderr
        .take()
        .map(|pipe| spawn_pipe_reader(pipe, Arc::clone(&stderr_buf)));

    let start = Instant::now();
    let mut timed_out = false;
    let mut wait_error = None;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break None;
                }
                thread::sleep(POLL_INTERVAL);
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                wait_error = Some(err.to_string());
                break None;
            }
        }
    };

    let grace = if status.is_some() {
        READER_GRACE
    } else {
        READER_TIMEOUT_GRACE
    };
    finish_pipe_reader(stdout_reader, grace);
    finish_pipe_reader(stderr_reader, grace);

    if timed_out {
        let stderr = stderr_tail(&stderr_buf);
        let detail = if stderr.is_empty() {
            String::new()
        } else {
            format!("\nstderr 尾部:\n{stderr}")
        };
        return Err(format!(
            "命令 `{label}` 超时（{} 秒）已终止{detail}",
            timeout.as_secs()
        ));
    }
    if let Some(err) = wait_error {
        let stderr = stderr_tail(&stderr_buf);
        let detail = if stderr.is_empty() {
            String::new()
        } else {
            format!("\nstderr 尾部:\n{stderr}")
        };
        return Err(format!("等待命令 `{label}` 失败: {err}{detail}"));
    }

    Ok(Output {
        status: status.expect("未超时且无等待错误时必须有退出状态"),
        stdout: buffer_snapshot(&stdout_buf),
        stderr: buffer_snapshot(&stderr_buf),
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn timeout_includes_stderr_tail() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo timed-out-marker >&2; exec sleep 5"]);
        let started = Instant::now();
        let err = run_command_with_timeout(&mut cmd, Duration::from_millis(200))
            .expect_err("短超时命令应当失败");
        assert!(err.contains("超时"), "错误信息应当说明超时: {err}");
        assert!(
            err.contains("timed-out-marker"),
            "错误信息应当包含 stderr 尾部: {err}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "超时后不应等待子进程自然结束"
        );
    }

    #[test]
    fn captures_stdout_and_status() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "printf ok; echo err >&2; exit 3"]);
        let output =
            run_command_with_timeout(&mut cmd, Duration::from_secs(5)).expect("命令应当正常结束");
        assert_eq!(output.stdout, b"ok".to_vec());
        assert_eq!(output.stderr, b"err\n".to_vec());
        assert_eq!(output.status.code(), Some(3));
    }
}
