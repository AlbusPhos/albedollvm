// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/main.rs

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
    /// Maintain the resolve_declare system C ABI whitelist.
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
