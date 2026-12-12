// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::submit;
use anyhow::{Result, ensure};
use std::cell::Cell;
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering, fence};
use tokio::sync::{Barrier, mpsc};

pub async fn test_atomic_cas_and_memory_order() -> Result<()> {
    let shared_counter = Arc::new(AtomicU64::new(0));
    let shared_flag = Arc::new(AtomicU64::new(0));
    let mut handles = Vec::new();

    for _ in 0..8 {
        let counter = shared_counter.clone();
        let flag = shared_flag.clone();
        handles.push(tokio::task::spawn_blocking(move || {
            for _ in 0..5_000 {
                let mut cur = black_box(counter.load(Ordering::Relaxed));
                loop {
                    match counter.compare_exchange_weak(
                        cur,
                        cur + 1,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    ) {
                        Ok(_) => break,
                        Err(actual) => cur = actual,
                    }
                }
            }
            fence(Ordering::SeqCst);
            flag.fetch_add(1, Ordering::Release);
        }));
    }

    for h in handles {
        h.await?;
    }

    ensure!(shared_flag.load(Ordering::Acquire) == 8);
    ensure!(
        shared_counter.load(Ordering::SeqCst) == 40_000,
        "Atomic CAS lost updates under obfuscation"
    );
    Ok(())
}
submit!(test_atomic_cas_and_memory_order);

thread_local! {
    static WORKER_TLS_SEED: Cell<u64> = const { Cell::new(0x55AA_55AA) };
}

pub async fn test_tls_across_async_workers() -> Result<()> {
    let mut handles = Vec::new();
    for id in 1..=16_u64 {
        handles.push(tokio::spawn(async move {
            WORKER_TLS_SEED.with(|cell| {
                let prev = cell.get();
                cell.set(prev.wrapping_add(id));
            });
            tokio::task::yield_now().await;
            let current = WORKER_TLS_SEED.get();
            ensure!(current >= 0x55AA_55AA, "TLS memory corrupted: {current:#x}");
            Ok::<(), anyhow::Error>(())
        }));
    }

    for h in handles {
        h.await??;
    }
    Ok(())
}
submit!(test_tls_across_async_workers);

pub async fn test_barrier_and_channel_fanout() -> Result<()> {
    let workers = 12;
    let barrier = Arc::new(Barrier::new(workers));
    let (tx, mut rx) = mpsc::channel::<u64>(workers);

    for i in 0..workers as u64 {
        let b = barrier.clone();
        let sender = tx.clone();
        tokio::spawn(async move {
            b.wait().await;
            sender.send(i * black_box(i)).await.unwrap();
        });
    }
    drop(tx);

    let mut sum = 0_u64;
    while let Some(v) = rx.recv().await {
        sum += black_box(v);
    }

    // 0^2 + 1^2 + ... + 11^2 = 506
    ensure!(sum == 506, "Channel fanout sum mismatch: {sum}");
    Ok(())
}
submit!(test_barrier_and_channel_fanout);
