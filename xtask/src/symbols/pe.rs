// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/symbols/pe.rs

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use anyhow::Result;
use object::Object;

use super::util::add_coff_name;

const SYSTEM_SUBDIRS: &[&str] = &["System32", "SysWOW64"];
const PE_EXTENSIONS: &[&str] = &["dll", "drv", "ocx", "cpl"];

pub(crate) fn collect_windows(root: &Path) -> Result<BTreeSet<String>> {
    let mut symbols = BTreeSet::new();
    for subdir in SYSTEM_SUBDIRS {
        let dir = root.join(subdir);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries {
            let path = entry?.path();
            if !path.is_file() || !has_pe_extension(&path) {
                continue;
            }
            add_pe_exports(&path, &mut symbols);
        }
    }
    Ok(symbols)
}

fn has_pe_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            PE_EXTENSIONS
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
        })
}

fn add_pe_exports(path: &Path, symbols: &mut BTreeSet<String>) {
    let Ok(data) = fs::read(path) else {
        return;
    };
    let Ok(file) = object::File::parse(&*data) else {
        return;
    };
    let Ok(exports) = file.exports() else {
        return;
    };
    for export in exports {
        let Ok(export) = export else {
            continue;
        };
        let name_or_ordinal = export.name();
        let Some(raw_name) = name_or_ordinal.name() else {
            continue;
        };
        if let Ok(name) = std::str::from_utf8(raw_name) {
            add_coff_name(symbols, name);
        }
    }
}
