// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf.rs

pub mod affine_encoding;
pub mod anti_disassembly;
pub mod basic_block_split;
pub mod control_flow_entanglement;
pub mod control_flow_flattening;
pub mod default_rules;
pub mod mixed_boolean_arithmetic;
pub mod remove_leak;
pub mod resolve_declare;
pub mod rust_remove_panic;
pub mod rust_toolchain;
pub mod slice_obfuscation;
pub mod target_func;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::{pdebug, pinfo, pwarn};
use serde::Deserialize;

/// 宽容数值反序列化：以有符号整数读取，负值与 `u8` 越界值饱和到 `u8` 范围；`usize` 超出当前平台范围时返回反序列化错误。
pub(crate) mod clamped_de {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer};

    /// 有符号整数饱和到 `u8` 范围（负数截为 0，过大截为 255），具体上限交由 `finalize()` 处理。
    pub fn u8<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
        let value = i64::deserialize(deserializer)?;
        Ok(value.clamp(0, i64::from(u8::MAX)) as u8)
    }

    /// 有符号整数转为 `usize`（负数截为 0；超过当前平台 `usize::MAX` 时返回反序列化错误）。
    pub fn usize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
        let value = i64::deserialize(deserializer)?;
        if value <= 0 {
            return Ok(0);
        }
        usize::try_from(value).map_err(D::Error::custom)
    }

    /// `Option<u8>` 版本：缺失保持 `None`，存在值饱和到 `u8` 范围。
    pub fn opt_u8<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u8>, D::Error> {
        let value = Option::<i64>::deserialize(deserializer)?;
        Ok(value.map(|v| v.clamp(0, i64::from(u8::MAX)) as u8))
    }

    /// `Option<usize>` 版本：缺失保持 `None`，负值截为 0，超过当前平台 `usize::MAX` 时返回反序列化错误。
    pub fn opt_usize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<usize>, D::Error> {
        let value = Option::<i64>::deserialize(deserializer)?;
        match value {
            None => Ok(None),
            Some(v) if v <= 0 => Ok(Some(0)),
            Some(v) => usize::try_from(v).map(Some).map_err(D::Error::custom),
        }
    }
}

const TAG: &str = "OLLVM_CONFIG";
const CONFIG_PATH_ENV: &str = "OLLVM_CONFIG";
const DEFAULT_CONFIG_FILE: &str = "ollvm.toml";

/// 全局唯一配置实例，进程内首次访问时通过 `LazyLock` 加载一次。
pub static CONFIG: LazyLock<OllvmConfig> = LazyLock::new(OllvmConfig::load);

/// 配置路径日志只展示文件名（超长截断），避免泄露用户目录结构。
fn config_path_label(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "<unnamed>".to_owned());
    const MAX_LABEL_CHARS: usize = 64;
    let mut chars = name.chars();
    let truncated: String = chars.by_ref().take(MAX_LABEL_CHARS).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

/// 将正则编译错误归类为安全摘要，避免错误文本回显模式内容（如命名分组）。
fn regex_error_reason(err: &regex::Error) -> String {
    match err {
        regex::Error::CompiledTooBig(limit) => format!("超出大小上限 {} 字节", limit),
        regex::Error::Syntax(_) => "正则语法错误".to_owned(),
        _ => "其他正则编译错误".to_owned(),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OllvmConfig {
    pub rust_toolchain: rust_toolchain::RustToolchainConfig,
    pub rust_remove_panic: rust_remove_panic::RustRemovePanicConfig,
    pub remove_leak: remove_leak::RemoveLeakConfig,
    pub target_func: target_func::TargetFuncConfig,
    pub slice_obfuscation: slice_obfuscation::SliceObfuscationConfig,
    pub resolve_declare: resolve_declare::ResolveDeclareConfig,
    pub basic_block_split: basic_block_split::BasicBlockSplitConfig,
    pub control_flow_entanglement: control_flow_entanglement::ControlFlowEntanglementConfig,
    pub control_flow_flattening: control_flow_flattening::ControlFlowFlatteningConfig,
    pub anti_disassembly: anti_disassembly::AntiDisassemblyConfig,
    pub affine_encoding: affine_encoding::AffineEncodingConfig,
    pub mixed_boolean_arithmetic: mixed_boolean_arithmetic::MixedBooleanArithmeticConfig,
}

impl OllvmConfig {
    fn load() -> Self {
        let mut cfg = Self::load_raw();
        cfg.remove_leak.finalize();
        cfg.rust_toolchain.finalize();
        cfg.slice_obfuscation.finalize();
        cfg.resolve_declare.finalize();
        cfg.basic_block_split.finalize();
        cfg.control_flow_entanglement.finalize();
        cfg.control_flow_flattening.finalize();
        cfg.anti_disassembly.finalize();
        cfg.affine_encoding.finalize();
        cfg.mixed_boolean_arithmetic.finalize();
        let cff_cfg = &cfg.control_flow_flattening;
        cfg.target_func.finalize(cff_cfg);
        cfg
    }

    fn load_raw() -> Self {
        let (path, is_explicit) = env::var_os(CONFIG_PATH_ENV)
            .filter(|path| !path.is_empty())
            .map(|path| (PathBuf::from(path), true))
            .unwrap_or_else(|| (PathBuf::from(DEFAULT_CONFIG_FILE), false));

        if !path.exists() {
            let label = config_path_label(&path);
            if is_explicit {
                pwarn!(
                    TAG,
                    "环境变量 {} 指定的配置文件不存在: {}，将使用默认配置。",
                    CONFIG_PATH_ENV,
                    label
                );
            } else {
                pdebug!(TAG, "未检测到 {}，使用内置默认配置。", label);
            }
            return Self::default();
        }

        let path_label = config_path_label(&path);
        let content = match fs::read_to_string(&path) {
            Ok(c) => c,
            Err(err) => {
                pwarn!(
                    TAG,
                    "无法读取配置文件 {}: {:?}，将使用默认配置。",
                    path_label,
                    err.kind()
                );
                return Self::default();
            }
        };

        match toml::from_str::<Self>(&content) {
            Ok(cfg) => {
                pdebug!(TAG, "已加载配置文件: {}", path_label);
                cfg
            }
            Err(err) => {
                let reason = if err.span().is_some() {
                    let summary = err.to_string();
                    summary.lines().next().unwrap_or("TOML 解析错误").to_owned()
                } else {
                    "TOML 字段类型或约束校验失败".to_owned()
                };
                pwarn!(
                    TAG,
                    "配置文件 {} 解析失败: {}，将使用默认配置。",
                    path_label,
                    reason
                );
                Self::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::conf::control_flow_entanglement::PredLevel;
    use crate::utils::conf::target_func::PassRule;

    #[test]
    fn test_target_func_rule_pass_subtables_attach_to_latest_rule() {
        let cfg: OllvmConfig = toml::from_str(
            r#"
            [rust_toolchain]
            toolchain = "stable"

            [[target_func.rules]]
            func = "mix64"
            path = ["demo"]
            exclude = false

            # 空行与注释不影响子表归属。
            [target_func.rules.passes.resolve_declare]
            level = 3

            [target_func.rules.passes.control_flow_entanglement]
            pred_level = "mixed"

            [[target_func.rules]]
            func = "second"

            [target_func.rules.passes.resolve_declare]
            level = 1

            [target_func.rules.passes.basic_block_split]
            max_added_blocks = 7

            [[target_func.rules]]
            func = "inline"
            passes = { resolve_declare = { level = 2 } }
            "#,
        )
        .expect("target_func 子表写法应成功解析");

        assert_eq!(cfg.target_func.rules.len(), 3);

        let first = &cfg.target_func.rules[0];
        assert_eq!(first.func.as_deref(), Some("mix64"));
        assert_eq!(first.path, vec!["demo".to_string()]);
        assert!(!first.exclude);
        match first.passes.get("resolve_declare") {
            Some(PassRule::ResolveDeclare(rule)) => assert_eq!(rule.level, Some(3)),
            other => panic!("第一条规则的 resolve_declare 归属错误: {other:?}"),
        }
        match first.passes.get("control_flow_entanglement") {
            Some(PassRule::ControlFlowEntanglement(rule)) => {
                assert_eq!(rule.pred_level, Some(PredLevel::Mixed));
                assert_eq!(rule.uncond_pct, None);
            }
            other => panic!("第一条规则的 ControlFlowEntanglement 归属错误: {other:?}"),
        }

        let second = &cfg.target_func.rules[1];
        assert_eq!(second.func.as_deref(), Some("second"));
        match second.passes.get("resolve_declare") {
            Some(PassRule::ResolveDeclare(rule)) => assert_eq!(rule.level, Some(1)),
            other => panic!("第二条规则的 resolve_declare 归属错误: {other:?}"),
        }
        match second.passes.get("basic_block_split") {
            Some(PassRule::BasicBlockSplit(rule)) => {
                assert_eq!(rule.split_pct, None);
                assert_eq!(rule.skip_total_blocks, None);
                assert_eq!(rule.max_added_blocks, Some(7));
            }
            other => panic!("第二条规则的 BasicBlockSplit 归属错误: {other:?}"),
        }

        let inline = &cfg.target_func.rules[2];
        assert_eq!(inline.func.as_deref(), Some("inline"));
        match inline.passes.get("resolve_declare") {
            Some(PassRule::ResolveDeclare(rule)) => assert_eq!(rule.level, Some(2)),
            other => panic!("第三条规则的内联 passes 解析错误: {other:?}"),
        }
        assert!(!inline.passes.contains_key("control_flow_entanglement"));
    }

    #[test]
    fn test_target_func_pass_subtable_edge_cases() {
        // 在任何 [[target_func.rules]] 之前定义子表应解析失败。
        let before_rule = toml::from_str::<OllvmConfig>(
            r#"
            [target_func.rules.passes.resolve_declare]
            level = 3

            [[target_func.rules]]
            func = "late"
            "#,
        );
        assert!(before_rule.is_err());

        // 同一规则内同时使用内联 passes 表与 passes 子表应因 TOML 表冲突失败。
        let mixed = toml::from_str::<OllvmConfig>(
            r#"
            [[target_func.rules]]
            func = "mixed"
            passes = { control_flow_entanglement = {} }

            [target_func.rules.passes.control_flow_entanglement]
            pred_level = "heavy"
            "#,
        );
        assert!(mixed.is_err());
    }

    #[test]
    fn test_unknown_fields_are_rejected_everywhere() {
        for raw in [
            "unknown_top_level = 1\n",
            "[rust_toolchain]\nunknown_field = 1\n",
            "[rust_toolchain]\nbuild_dir_typo = 1\n",
            "[rust_remove_panic]\nunknown_field = 1\n",
            "[remove_leak]\nunknown_field = 1\n",
            "[[remove_leak.rules]]\nname = \"x\"\nregex = \"a\"\nunknown_field = 1\n",
            "[slice_obfuscation]\nunknown_field = 1\n",
            "[[slice_obfuscation.rules]]\nname = \"x\"\nsubstr = [\"a\"]\nunknown_field = 1\n",
            "[resolve_declare]\nunknown_field = 1\n",
            "[target_func]\nunknown_field = 1\n",
            "[[target_func.rules]]\nfunc = \"x\"\nunknown_field = 1\n",
        ] {
            assert!(
                toml::from_str::<OllvmConfig>(raw).is_err(),
                "应拒绝未知字段:\n{raw}"
            );
        }

        // 已有别名字段不受 deny_unknown_fields 影响。
        let cfg: OllvmConfig = toml::from_str(
            r#"
            [rust_toolchain]
            build_dir = "/tmp/albedollvm"
            heap_size = 8192
            "#,
        )
        .expect("别名字段应正常解析");
        assert_eq!(cfg.rust_toolchain.target_dir, "/tmp/albedollvm");
        assert_eq!(cfg.rust_toolchain.talc_heap_size, 8192);
    }

    #[test]
    fn test_config_path_label_redacts_directories() {
        assert_eq!(
            config_path_label(Path::new("/home/alice/secret/ollvm.toml")),
            "ollvm.toml"
        );
        assert_eq!(config_path_label(Path::new("/")), "<unnamed>");
    }

    #[test]
    fn test_out_of_range_numeric_fields_are_clamped() {
        let cfg: OllvmConfig = toml::from_str(
            r#"
            [rust_toolchain]
            talc_heap_size = -1

            [resolve_declare]
            other_pct = 256
            other_level = 300

            [remove_leak]
            enabled = false

            [[remove_leak.rules]]
            name = "ClampRule"
            min_len = -5
            max_len = 999

            [[target_func.rules]]
            passes = { basic_block_split = { split_pct = 200, max_added_blocks = -3 } }
            "#,
        )
        .expect("越界数值字段应可反序列化并截断");
        assert_eq!(cfg.rust_toolchain.talc_heap_size, 0);
        assert_eq!(cfg.resolve_declare.other_pct, 255);
        assert_eq!(cfg.resolve_declare.other_level, 255);
        assert_eq!(cfg.remove_leak.rules[0].min_len, 0);
        assert_eq!(cfg.remove_leak.rules[0].max_len, Some(999));
    }
}
