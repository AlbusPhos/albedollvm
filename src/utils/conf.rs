// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// src/utils/conf.rs

//! 配置加载与校验核心：解析 `OLLVM_CONFIG` / 工作目录 `ollvm.toml`（或内置默认值），
//! 提供宽容数值反序列化，并依次调用各配置段 `finalize()` 校验与归一。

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

use crate::{pdebug, perror, pinfo, pwarn};
use serde::Deserialize;

/// 宽容数值反序列化：以有符号整数读取，负值告警后按字段语义归一：
/// `u8` 饱和到 `0..=255`；`usize` 负值告警后按 `0` 处理；
/// `Option<u8>` 负值告警后按 `0` 处理；`Option<usize>` 负值回退为 `None`（继承全局默认）；
/// `usize` 超出当前平台范围时返回反序列化错误。
pub(crate) mod clamped_de {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer};

    use super::TAG;
    use crate::pwarn;

    /// 负值告警文案。`0` 的字段语义并不统一（跳过全部 / 不处理 / 无上限），
    /// 这里只说明归一结果，不写死「无上限」。
    pub(super) fn negative_numeric_warning(value: i64, fallback: &str) -> String {
        format!("配置数值 {value} 为负数，已{fallback}。")
    }

    /// 负值统一告警并说明归一结果，具体语义由字段在 `finalize()` 中解释。
    fn warn_negative(value: i64, fallback: &str) {
        pwarn!(TAG, "{}", negative_numeric_warning(value, fallback));
    }

    /// 有符号整数饱和到 `u8` 范围（负数告警后截为 0，过大截为 255），具体上限交由 `finalize()` 处理。
    pub fn u8<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
        let value = i64::deserialize(deserializer)?;
        if value < 0 {
            warn_negative(value, "按 0 处理");
        }
        Ok(value.clamp(0, i64::from(u8::MAX)) as u8)
    }

    /// 有符号整数转为 `usize`（负值告警后按 0 处理；超过当前平台 `usize::MAX` 时返回反序列化错误）。
    pub fn usize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
        let value = i64::deserialize(deserializer)?;
        if value < 0 {
            warn_negative(value, "按 0 处理");
            return Ok(0);
        }
        usize::try_from(value).map_err(D::Error::custom)
    }

    /// `Option<u8>` 版本：缺失保持 `None`，存在值饱和到 `u8` 范围。
    pub fn opt_u8<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u8>, D::Error> {
        let value = Option::<i64>::deserialize(deserializer)?;
        Ok(value.map(|v| {
            if v < 0 {
                warn_negative(v, "按 0 处理");
            }
            v.clamp(0, i64::from(u8::MAX)) as u8
        }))
    }

    /// `Option<usize>` 版本：缺失保持 `None`，负值告警后回退为 `None`（继承全局默认），
    /// 超过当前平台 `usize::MAX` 时返回反序列化错误。
    pub fn opt_usize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<usize>, D::Error> {
        let value = Option::<i64>::deserialize(deserializer)?;
        match value {
            None => Ok(None),
            Some(v) if v < 0 => {
                warn_negative(v, "回退为未设置并继承全局默认");
                Ok(None)
            }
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

/// 将 TOML 解析错误定位到首个错误行（含行号、行内字节列偏移 + 1 与该行内容，超长行截断）。
///
/// `toml::de::Error` 不保证错误信息带位置，缺失 span 时返回空字符串。
fn toml_error_context(content: &str, err: &toml::de::Error) -> String {
    let Some(span) = err.span() else {
        return String::new();
    };
    let mut offset = span.start.min(content.len());
    // span 位于多字节字符中间时回退到字符边界，避免切片 panic。
    while offset > 0 && !content.is_char_boundary(offset) {
        offset -= 1;
    }
    let line_start = content[..offset].rfind('\n').map_or(0, |index| index + 1);
    let line_no = content[..offset]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
        + 1;
    let column = offset - line_start + 1;
    let line = content[line_start..]
        .lines()
        .next()
        .unwrap_or("")
        .trim_end();
    const MAX_LINE_CHARS: usize = 160;
    let mut chars = line.chars();
    let mut preview: String = chars.by_ref().take(MAX_LINE_CHARS).collect();
    if chars.next().is_some() {
        preview.push('…');
    }
    format!("（第 {line_no} 行第 {column} 列: {preview}）")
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
        cfg.rust_remove_panic.finalize();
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
                // 解析失败是用户可行动的错误：以 error 级别输出完整文件路径、首个错误行
                // 与位置，便于直接定位配置拼写或类型问题。
                let context = toml_error_context(&content, &err);
                let summary = err.to_string();
                let reason = summary.lines().next().unwrap_or("TOML 解析错误");
                perror!(
                    TAG,
                    "配置文件 {} 解析失败{}: {}，将使用默认配置。",
                    path.display(),
                    context,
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
            passes = { basic_block_split = { split_pct = 200, max_added_blocks = -3, skip_total_blocks = -1 } }
            "#,
        )
        .expect("越界数值字段应可反序列化并截断");
        assert_eq!(cfg.rust_toolchain.talc_heap_size, 0);
        assert_eq!(cfg.resolve_declare.other_pct, 255);
        assert_eq!(cfg.resolve_declare.other_level, 255);
        assert_eq!(cfg.remove_leak.rules[0].min_len, 0);
        assert_eq!(cfg.remove_leak.rules[0].max_len, Some(999));
        match cfg.target_func.rules[0].passes.get("basic_block_split") {
            Some(PassRule::BasicBlockSplit(rule)) => {
                assert_eq!(rule.split_pct, Some(200));
                // Option 字段的负值回退为 None（继承全局默认），而非静默变成 0。
                assert_eq!(rule.max_added_blocks, None);
                assert_eq!(rule.skip_total_blocks, None);
            }
            other => panic!("basic_block_split 规则解析错误: {other:?}"),
        }
    }

    #[test]
    fn test_toml_error_context_points_at_first_error_line() {
        let content = "[rust_toolchain]\ntoolchain = \"stable\"\ntalc_heap_size = \"big\"\n";
        let err = toml::from_str::<OllvmConfig>(content).expect_err("类型错误应解析失败");
        let context = toml_error_context(content, &err);
        assert!(context.contains("第 3 行"), "定位错误行失败: {context}");
        assert!(
            context.contains("talc_heap_size"),
            "应包含错误行内容: {context}"
        );

        let content = "[rust_toolchain\n";
        let err = toml::from_str::<OllvmConfig>(content).expect_err("语法错误应解析失败");
        let context = toml_error_context(content, &err);
        assert!(context.contains("第 1 行"), "定位语法错误失败: {context}");
    }

    #[test]
    fn negative_usize_warning_does_not_claim_unlimited() {
        let warning = clamped_de::negative_numeric_warning(-1, "按 0 处理");
        assert!(
            !warning.contains("无上限"),
            "负值告警不得写死无上限: {warning}"
        );
        assert!(
            warning.contains("已按 0 处理"),
            "告警应只说明已按 0 处理: {warning}"
        );
        let unset = clamped_de::negative_numeric_warning(-3, "回退为未设置并继承全局默认");
        assert!(!unset.contains("无上限"), "{unset}");

        // skip_total_insts = 0 表示跳过全部非空函数，不是无上限。
        let cfg: mixed_boolean_arithmetic::MixedBooleanArithmeticConfig =
            toml::from_str("skip_total_insts = -1\n").expect("负值应可反序列化");
        assert_eq!(cfg.skip_total_insts, 0);
    }
}
