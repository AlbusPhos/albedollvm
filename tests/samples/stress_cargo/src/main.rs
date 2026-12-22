// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// 统一的llvm pass压测项目

mod cfg_switch;
mod check;
mod concurrency;
mod const_slice;
mod ffi_abi;
mod inline_asm;
mod intrinsics_fp;
mod regex_dfa;
mod simd;
mod unknown_vm;
mod unknown_vm_checks;
#[cfg(feature = "panic-probes")]
mod unwind;
mod web;

use std::any::Any;
use std::panic::AssertUnwindSafe;
use std::time::Duration;

use anyhow::{Result, anyhow, ensure};
use futures_util::FutureExt;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

use crate::check::Item;

const MAX_CONCURRENCY: usize = 30;
const ITEM_TIMEOUT: Duration = Duration::from_secs(15);

struct CheckOutcome {
    mode: String,
    name: String,
    result: std::result::Result<(), String>,
}

fn spawn_check(set: &mut JoinSet<CheckOutcome>, item: &'static Item) {
    set.spawn(async move {
        let mode = item.mode.to_string();
        let name = item.name.to_string();

        let execution = AssertUnwindSafe(timeout(ITEM_TIMEOUT, async move {
            (item.check)()
                .await
                .map(|_| ())
                .map_err(|err| format!("{:#}", err))
        }))
        .catch_unwind()
        .await;

        let result = match execution {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(format!("检查超时（超过 {} 秒）", ITEM_TIMEOUT.as_secs())),
            Err(payload) => Err(format!(
                "检查发生 panic：{}",
                panic_payload_to_string(payload.as_ref())
            )),
        };

        CheckOutcome { mode, name, result }
    });
}

fn panic_payload_to_string(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "无法解析 panic 内容".to_owned()
    }
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<()> {
    std::thread::spawn(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                web::service().await;
            });
    });

    for _ in 0..600 {
        if web::PORT.load(std::sync::atomic::Ordering::Acquire) != 0 {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }

    ensure!(
        web::PORT.load(std::sync::atomic::Ordering::Acquire) != 0,
        "Web service failed to start within 30s"
    );

    let mut iter = inventory::iter::<Item>.into_iter();
    let mut set = JoinSet::<CheckOutcome>::new();
    let mut results = Vec::new();

    for item in iter.by_ref().take(MAX_CONCURRENCY) {
        spawn_check(&mut set, item);
    }

    while let Some(join_res) = set.join_next().await {
        results.push(join_res?);

        if let Some(item) = iter.next() {
            spawn_check(&mut set, item);
        }
    }

    println!("pass:");
    for result in &results {
        if result.result.is_ok() {
            println!("  {:<26} {}", result.mode, result.name);
        }
    }

    println!("fail:");
    for result in &results {
        if let Err(error) = &result.result {
            println!("  {:<26} {}", result.mode, result.name);
            for line in error.lines() {
                println!("    {}", line);
            }
        }
    }

    if results.iter().any(|result| result.result.is_err()) {
        return Err(anyhow!("存在失败"));
    }

    Ok(())
}
