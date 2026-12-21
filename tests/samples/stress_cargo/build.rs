// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

fn main() {
    cxx_build::bridge("src/ffi_abi.rs")
        .file("src/cxx_bridge.cpp")
        .std("c++17")
        .compile("stress_cxx_bridge");

    println!("cargo:rerun-if-changed=src/cxx_bridge.hpp");
    println!("cargo:rerun-if-changed=src/cxx_bridge.cpp");
}
