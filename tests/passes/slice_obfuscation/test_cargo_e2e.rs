// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// tests/passes/slice_obfuscation/test_cargo_e2e.rs

//
// 场景：效果验证——命中规则的密钥必须从二进制中彻底消失，且运行期解密
// 结果正确。

#[path = "../../common/mod.rs"]
mod common;

use std::fs;

#[test]
fn run() {
    let toml = r#"
        [rust_toolchain]
        toolchain = "__TEST_TOOLCHAIN__"
        allocator = "talc"

        [slice_obfuscation]
        enabled = true
        other_pct = 0

        [[slice_obfuscation.rules]]
        name = "SoE2ESecret"
        min_len = 24
        max_len = 256
        substr = ["sk-live-so-e2e-"]
        regex = 'sk-live-so-e2e-[0-9a-f]{16}'
        level = 2
    "#;

    let bin_path = common::build_demo_atest("slice_obfuscation", "so", "so", Some(toml));

    common::run_demo(&bin_path, &[]);

    let bin_bytes = fs::read(&bin_path).expect("read compiled binary");
    let bin_lossy = String::from_utf8_lossy(&bin_bytes);
    assert!(
        !bin_lossy.contains("sk-live-so-e2e-0123456789abcdef"),
        "明文敏感字节串不应存在于编译后的二进制文件中"
    );
    assert!(
        !bin_lossy.contains("Bearer sk-live-so-e2e-"),
        "明文前缀与特征子串不应存在于编译后的二进制文件中"
    );
}
