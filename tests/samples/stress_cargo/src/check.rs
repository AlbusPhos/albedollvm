// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use anyhow::Result;
use std::future::Future;
use std::pin::Pin;

pub type BoxFuture = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

pub struct Item {
    pub mode: &'static str,
    pub name: &'static str,
    pub check: fn() -> BoxFuture,
}
inventory::collect!(Item);

#[macro_export]
macro_rules! submit {
    ($check:ident) => {
        inventory::submit! {
            $crate::check::Item {
                mode: module_path!(),
                name: stringify!($check),
                check: || ::std::boxed::Box::pin($check()),
            }
        }
    };
}
