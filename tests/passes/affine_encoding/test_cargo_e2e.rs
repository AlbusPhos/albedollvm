// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/affine_encoding/test_cargo_e2e.rs

#[path = "../../common/mod.rs"]
mod common;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [affine_encoding]
        enabled = true
        other_pct = 0
        skip_total_insts = 20000
        max_replaced_insts = 4096
        min_bitwidth = 8
        encode_pct = 100
        rekey_pct = 100

        [[target_func.rules]]
        path = ["atest"]
        passes = { affine_encoding = {} }
        exclude = false
    "#;

    let bin_path = common::build_demo_atest("affine_encoding", "ae", "affine_encoding", Some(toml));
    common::run_demo(&bin_path, &[]);
}
