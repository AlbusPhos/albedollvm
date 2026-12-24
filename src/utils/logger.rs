// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/logger.rs

//! 插件日志后端：解析 `OLLVM_LOG_LEVEL` / `OLLVM_LOG_COLOR` 与 `NO_COLOR`，
//! 向 stderr 输出带级别前缀的日志；宿主已安装 logger 时保留宿主后端与级别。

use core::fmt;
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::env;
use std::io::{self, IsTerminal, Write};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

static LOGGER: Logger = Logger;
static INIT: Once = Once::new();

static COLOR_STDERR: AtomicBool = AtomicBool::new(false);

struct Logger;

impl Log for Logger {
    #[inline]
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }

        let use_color = COLOR_STDERR.load(Ordering::Relaxed);

        let prefix = match (record.level(), use_color) {
            (Level::Error, true) => "\x1b[1;31m[x]\x1b[0m", // 红色 + 粗体
            (Level::Error, false) => "[x]",
            (Level::Warn, true) => "\x1b[1;33m[!]\x1b[0m", // 黄色 + 粗体
            (Level::Warn, false) => "[!]",
            (Level::Info, true) => "\x1b[1;32m[*]\x1b[0m", // 绿色 + 粗体
            (Level::Info, false) => "[*]",
            (Level::Debug | Level::Trace, true) => "\x1b[1;90m[-]\x1b[0m", // 灰色 + 粗体
            (Level::Debug | Level::Trace, false) => "[-]",
        };

        let mut stderr = io::stderr().lock();
        let _ = writeln!(stderr, "{} {}", prefix, record.args());
    }

    fn flush(&self) {
        let _ = io::stderr().flush();
    }
}

fn resolve_log_level() -> LevelFilter {
    match env::var("OLLVM_LOG_LEVEL") {
        Ok(value) => {
            let s = value.trim();
            if s.eq_ignore_ascii_case("TRACE") {
                LevelFilter::Trace
            } else if s.eq_ignore_ascii_case("DEBUG") {
                LevelFilter::Debug
            } else if s.eq_ignore_ascii_case("INFO") {
                LevelFilter::Info
            } else if s.eq_ignore_ascii_case("WARN") {
                LevelFilter::Warn
            } else if s.eq_ignore_ascii_case("ERROR") {
                LevelFilter::Error
            } else if s.eq_ignore_ascii_case("NONE") || s.eq_ignore_ascii_case("OFF") {
                LevelFilter::Off
            } else {
                LevelFilter::Warn
            }
        }
        Err(_) => LevelFilter::Warn,
    }
}

fn resolve_color_setting() -> bool {
    if let Ok(val) = env::var("OLLVM_LOG_COLOR") {
        let s = val.trim();
        if s.eq_ignore_ascii_case("always")
            || s.eq_ignore_ascii_case("force")
            || s.eq_ignore_ascii_case("true")
            || s == "1"
        {
            return true;
        }
        if s.eq_ignore_ascii_case("never")
            || s.eq_ignore_ascii_case("none")
            || s.eq_ignore_ascii_case("false")
            || s == "0"
        {
            return false;
        }
    }

    if env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return false;
    }

    io::stderr().is_terminal()
}

/// 初始化插件日志后端；仅在首次调用时解析日志级别与颜色设置。
///
/// 若宿主进程已安装其它 logger，不改写宿主全局级别并提示继续使用宿主后端。
pub fn init_logger() {
    INIT.call_once(|| {
        COLOR_STDERR.store(resolve_color_setting(), Ordering::Relaxed);

        let level = resolve_log_level();
        if log::set_logger(&LOGGER).is_ok() {
            log::set_max_level(level);
        } else {
            // 宿主进程已安装其它 logger 时不得改写宿主全局级别，保留宿主日志行为。
            eprintln!("[!] [Logger] 日志后端已初始化；继续使用宿主日志后端与级别");
        }
    });
}

/// 判断指定日志级别在当前构建与运行时是否启用。
#[inline(always)]
pub fn is_log_enabled(level: Level) -> bool {
    level <= log::STATIC_MAX_LEVEL && level <= log::max_level()
}

/// 日志前缀标签：去除包裹方括号后按固定 24 字符宽度右填充。
pub struct Bracket<'a>(pub &'a str);

impl fmt::Display for Bracket<'_> {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const WIDTH: usize = 24;

        let clean = self.0.trim_start_matches('[').trim_end_matches(']');
        let display = match clean.char_indices().nth(WIDTH) {
            Some((idx, _)) => &clean[..idx],
            None => clean,
        };

        write!(f, "[{:<WIDTH$}]", display)
    }
}

/// 日志短文件名：取路径末段，超过 40 字符时保留头 24 字符与尾 14 字符（中间以 `..` 省略）。
pub struct Short<'a>(pub &'a str);

impl fmt::Display for Short<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const MAX_LEN: usize = 40;
        const HEAD_LEN: usize = 24;
        const TAIL_LEN: usize = MAX_LEN - HEAD_LEN - 2;

        let clean = self.0.trim_start_matches('[').trim_end_matches(']');
        let base = clean.rsplit(['/', '\\']).next().unwrap_or(clean);

        if base.chars().count() <= MAX_LEN {
            return write!(f, "[{:<MAX_LEN$}]", base);
        }

        let head_end = base
            .char_indices()
            .nth(HEAD_LEN)
            .map_or(base.len(), |(idx, _)| idx);
        let tail_start = base
            .char_indices()
            .rev()
            .nth(TAIL_LEN - 1)
            .map_or(0, |(idx, _)| idx);

        if head_end >= tail_start {
            write!(f, "[{:<MAX_LEN$}]", base)
        } else {
            write!(f, "[{}..{}]", &base[..head_end], &base[tail_start..])
        }
    }
}

macro_rules! log {
    // 纯消息。
    ($level:expr, $fmt:literal $(, $($arg:tt)+)?) => {{
        let lvl: ::log::Level = $level;
        if $crate::utils::logger::is_log_enabled(lvl) {
            ::log::log!(lvl, $fmt $(, $($arg)+)?);
        }
    }};

    // 带 TAG。
    ($level:expr, $tag:expr, $fmt:literal $(, $($arg:tt)+)?) => {{
        let lvl: ::log::Level = $level;
        if $crate::utils::logger::is_log_enabled(lvl) {
            ::log::log!(
                lvl,
                ::core::concat!("{} ", $fmt),
                $crate::utils::logger::Bracket($tag)
                $(, $($arg)+)?
            );
        }
    }};

    // 带 TAG 与上下文（模块或函数）。
    ($level:expr, $tag:expr, $ctx:expr, $fmt:literal $(, $($arg:tt)+)?) => {{
        let lvl: ::log::Level = $level;
        if $crate::utils::logger::is_log_enabled(lvl) {
            ::log::log!(
                lvl,
                ::core::concat!("{} {} ", $fmt),
                $crate::utils::logger::Bracket($tag),
                $crate::utils::logger::Short(&$ctx.name())
                $(, $($arg)+)?
            );
        }
    }};
}
pub use log;

#[macro_export]
macro_rules! perror {
    ($($tt:tt)+) => { $crate::utils::logger::log!(::log::Level::Error, $($tt)+) };
}
#[macro_export]
macro_rules! pwarn {
    ($($tt:tt)+) => { $crate::utils::logger::log!(::log::Level::Warn, $($tt)+) };
}
#[macro_export]
macro_rules! pinfo {
    ($($tt:tt)+) => { $crate::utils::logger::log!(::log::Level::Info, $($tt)+) };
}
#[macro_export]
macro_rules! pdebug {
    ($($tt:tt)+) => { $crate::utils::logger::log!(::log::Level::Debug, $($tt)+) };
}
#[macro_export]
macro_rules! ptrace {
    ($($tt:tt)+) => { $crate::utils::logger::log!(::log::Level::Trace, $($tt)+) };
}
