// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/main.rs

//! `cargo xtask` 入口：符号资产维护与 CI 定向测试计划子命令。

mod ci;
mod symbols;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(version, about = "Albedollvm repository maintenance tasks")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 维护 resolve_declare 的系统 C ABI 白名单。
    Symbols {
        #[command(subcommand)]
        command: symbols::SymbolsCommand,
    },
    /// 根据提交信息解析 cargo test 定向测试范围。
    CiTestPlan(ci::CiTestPlanArgs),
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Symbols { command } => symbols::run(command),
        Command::CiTestPlan(args) => ci::run(args),
    }
}
