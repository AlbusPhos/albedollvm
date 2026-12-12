// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::submit;
use anyhow::{Result, ensure};
use std::hint::black_box;
use std::panic::{AssertUnwindSafe, catch_unwind, set_hook, take_hook};
use std::sync::{Arc, Mutex, Once};

struct DropGuard {
    id: usize,
    trace: Arc<Mutex<Vec<usize>>>,
}

impl Drop for DropGuard {
    fn drop(&mut self) {
        self.trace.lock().unwrap().push(self.id);
    }
}

/// 仅注册一次过滤 Hook：静默预期的探测 panic，保留其他真实崩溃的完整堆栈
fn install_quiet_probe_hook() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let prev = take_hook();
        set_hook(Box::new(move |info| {
            let msg = info
                .payload()
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
                .unwrap_or("");

            if msg != "ollvm_unwind_probe" && msg != "async_task_panic" {
                prev(info);
            }
        }));
    });
}

pub async fn test_panic_unwind_drop_order() -> Result<()> {
    install_quiet_probe_hook();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let trace_clone = trace.clone();

    let caught = catch_unwind(AssertUnwindSafe(move || {
        let _g1 = black_box(DropGuard {
            id: 1,
            trace: trace_clone.clone(),
        });
        let _g2 = black_box(DropGuard {
            id: 2,
            trace: trace_clone.clone(),
        });
        {
            let _g3 = black_box(DropGuard {
                id: 3,
                trace: trace_clone.clone(),
            });
        }
        panic!("ollvm_unwind_probe");
    }));

    ensure!(caught.is_err(), "Expected panic to be caught");
    let order = trace.lock().unwrap().clone();
    ensure!(
        order == vec![3, 2, 1],
        "RAII drop order broken during unwind: {order:?}"
    );
    Ok(())
}
submit!(test_panic_unwind_drop_order);

pub async fn test_tokio_task_panic_isolation() -> Result<()> {
    install_quiet_probe_hook();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let t1 = trace.clone();

    let panicking_handle = tokio::spawn(async move {
        let _g = black_box(DropGuard { id: 99, trace: t1 });
        tokio::task::yield_now().await;
        panic!("async_task_panic");
    });

    let healthy_handle = tokio::spawn(async move { black_box(42_u32) });

    let err = panicking_handle.await.unwrap_err();
    ensure!(err.is_panic(), "Expected JoinError::is_panic()");
    ensure!(healthy_handle.await? == 42);
    ensure!(*trace.lock().unwrap() == vec![99]);
    Ok(())
}
submit!(test_tokio_task_panic_isolation);

pub async fn test_async_drop_flags_across_yield() -> Result<()> {
    let trace = Arc::new(Mutex::new(Vec::new()));

    let mut opt_guard = Some(DropGuard {
        id: 10,
        trace: trace.clone(),
    });
    tokio::task::yield_now().await;

    if black_box(true) {
        let taken = black_box(opt_guard.take());
        drop(taken);
    }

    tokio::task::yield_now().await;
    drop(opt_guard);

    let order = trace.lock().unwrap().clone();
    ensure!(
        order == vec![10],
        "Async drop flag corrupted (double or missing drop): {order:?}"
    );
    Ok(())
}
submit!(test_async_drop_flags_across_yield);
