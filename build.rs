// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// build.rs

//
// 将 assets/symbols/*.symbols 压缩到 OUT_DIR，供 include_bytes! 嵌入。
// 源资产保持纯文本，方便 review 和 `cargo xtask symbols check` 校验。

use std::{env, fs, path::PathBuf};

struct Asset {
    name: &'static str,
    file: &'static str,
    allow_empty: bool,
}

const ASSETS: &[Asset] = &[
    Asset {
        name: "elf",
        file: "elf.symbols",
        allow_empty: false,
    },
    Asset {
        name: "macho",
        file: "macho.symbols",
        allow_empty: true,
    },
    Asset {
        name: "coff",
        file: "coff.symbols",
        allow_empty: false,
    },
];

fn main() {
    add_llvm_rpath();
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR 未设置"));

    for asset in ASSETS {
        println!("cargo:rerun-if-changed=assets/symbols/{}", asset.file);

        let path = PathBuf::from("assets/symbols").join(asset.file);
        let raw =
            fs::read(&path).unwrap_or_else(|err| panic!("读取 {} 失败: {err}", path.display()));
        // Windows 上 Git 可能把文本转为 CRLF（.gitattributes 已锁定 LF，
        // 这里再做一次归一化兜底）；符号本身是 ASCII 标识符，不含 CR。
        let bytes: Vec<u8> = raw.into_iter().filter(|&byte| byte != b'\r').collect();
        validate(&bytes, asset.file, asset.allow_empty);

        let compressed = lz4_flex::compress_prepend_size(&bytes);
        let out = out_dir.join(format!("{}.symbols.lz4", asset.name));
        fs::write(&out, compressed)
            .unwrap_or_else(|err| panic!("写入 {} 失败: {err}", out.display()));
    }
}

/// 在 macOS 上给插件写入 LLVM 的 rpath，避免依赖全局 DYLD_LIBRARY_PATH。
///
/// 全局 DYLD_LIBRARY_PATH 会让 stable rustc 错误加载 LLVM 21 的 libLLVM.dylib，
/// 而 rustc 自身可能是用 LLVM 22/23 构建的。只把 rpath 写进本插件更安全。
fn add_llvm_rpath() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let Some(prefix) = env::vars().find_map(|(key, value)| {
        (key.starts_with("LLVM_SYS_") && key.ends_with("_PREFIX")).then_some(value)
    }) else {
        return;
    };
    let lib = PathBuf::from(prefix).join("lib");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
}

fn validate(bytes: &[u8], file: &str, allow_empty: bool) {
    assert!(bytes.is_ascii(), "{file} 必须是纯 ASCII");
    assert!(!bytes.contains(&b'\r'), "{file} 必须使用 LF 换行");

    if bytes.is_empty() {
        assert!(allow_empty, "{file} 不能为空");
        return;
    }

    assert!(bytes.ends_with(b"\n"), "{file} 末尾必须有一个换行符");

    let body = &bytes[..bytes.len() - 1];
    let mut prev: Option<&[u8]> = None;
    for line in body.split(|&byte| byte == b'\n') {
        assert!(!line.is_empty(), "{file} 包含空行");
        if let Some(prev) = prev {
            assert!(
                prev < line,
                "{file} 必须严格递增: {:?} >= {:?}",
                String::from_utf8_lossy(prev),
                String::from_utf8_lossy(line)
            );
        }
        prev = Some(line);
    }
}
