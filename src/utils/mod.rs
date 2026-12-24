// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/mod.rs

//! 插件共享工具：配置加载（`conf`）、LLVM IR 改写与 rs2ir 基础设施（`ir_utils`）
//! 与日志后端（`logger`）。

pub(crate) mod conf;
pub(crate) mod ir_utils;
pub(crate) mod logger;
