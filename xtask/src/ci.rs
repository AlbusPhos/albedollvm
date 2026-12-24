// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// xtask/src/ci.rs

//! CI 定向测试计划：从提交信息中的 `[TEST_PASSES ...]` 生成 `cargo test` 目标参数，
//! 全量计划路径同时校验 `tests/passes/*` 与 `Cargo.toml` 的 `[[test]]` 注册一致性，
//! 并拆分 WSL2 目标参数与 `GITHUB_OUTPUT` 字段（`scoped` / `passes` / `test_args` 等）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde_json::Value;

use crate::symbols::util::workspace_root;

const MARKER: &str = "[TEST_PASSES";

/// 文档 / CI 约定中的短名到规范目录名的映射。
const PASS_ALIASES: &[(&str, &str)] = &[
    ("rl", "remove_leak"),
    ("rp", "rust_remove_panic"),
    ("so", "slice_obfuscation"),
    ("rd", "resolve_declare"),
    ("bbs", "basic_block_split"),
    ("cfe", "control_flow_entanglement"),
    ("cff", "control_flow_flattening"),
    ("ad", "anti_disassembly"),
    ("mba", "mixed_boolean_arithmetic"),
    ("ae", "affine_encoding"),
];

#[derive(Debug, Args)]
pub(crate) struct CiTestPlanArgs {
    /// 提交信息文本（与 --message-file 二选一，均未指定时视为无标记）。
    #[arg(long, conflicts_with = "message_file")]
    message: Option<String>,
    /// 包含完整提交信息的文件。
    #[arg(long, conflicts_with = "message")]
    message_file: Option<PathBuf>,
    /// 以 GitHub Actions `GITHUB_OUTPUT` 格式追加输出。
    #[arg(long)]
    github_output: Option<PathBuf>,
}

pub(crate) fn run(args: CiTestPlanArgs) -> Result<()> {
    let message = match (args.message, args.message_file) {
        (Some(message), None) => message,
        (None, Some(path)) => fs::read_to_string(&path)
            .with_context(|| format!("无法读取提交信息文件 {}", path.display()))?,
        (None, None) => String::new(),
        (Some(_), Some(_)) => unreachable!("clap conflicts_with 已限制"),
    };

    let plan = resolve_plan(&message, &workspace_root())?;
    if plan.scoped {
        println!("[ci-test-plan] 定向测试 Pass: {}", plan.passes.join(", "));
        println!("[ci-test-plan] 测试目标: {}", plan.targets.join(", "));
        if !plan.wsl2_targets.is_empty() {
            println!(
                "[ci-test-plan] WSL2 测试目标: {}",
                plan.wsl2_targets.join(", ")
            );
        }
    } else {
        println!("[ci-test-plan] 未指定 TEST_PASSES，运行全量测试");
    }

    if let Some(path) = args.github_output {
        let content = format_github_output(&plan);
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("无法打开 GITHUB_OUTPUT 文件 {}", path.display()))?;
        file.write_all(content.as_bytes())
            .with_context(|| format!("无法写入 GITHUB_OUTPUT 文件 {}", path.display()))?;
    }

    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
struct TestPlan {
    scoped: bool,
    passes: Vec<String>,
    targets: Vec<String>,
    test_args: String,
    wsl2_targets: Vec<String>,
    wsl2_test_args: String,
    /// 本次计划是否为定向筛选模式；为 `true` 且 `wsl2_test_args` 为空时表示没有
    /// WSL2 目标，下游应跳过而不是把空参数解释为「运行全部 WSL2 测试」。
    wsl2_scoped: bool,
}

impl TestPlan {
    fn full(wsl2_targets: Vec<String>) -> Self {
        let wsl2_test_args = build_test_args(&wsl2_targets);
        Self {
            scoped: false,
            passes: Vec::new(),
            targets: Vec::new(),
            test_args: String::new(),
            wsl2_targets,
            wsl2_test_args,
            wsl2_scoped: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TestTarget {
    name: String,
    path: PathBuf,
}

type PassTargets = BTreeMap<String, Vec<TestTarget>>;

fn format_github_output(plan: &TestPlan) -> String {
    format!(
        "scoped={}\npasses={}\ntest_args={}\nwsl2_test_args={}\nwsl2_scoped={}\n",
        plan.scoped,
        plan.passes.join(","),
        plan.test_args,
        plan.wsl2_test_args,
        plan.wsl2_scoped
    )
}

fn resolve_plan(message: &str, root: &Path) -> Result<TestPlan> {
    let raw_passes = parse_test_passes(message)?;
    let pass_targets = load_pass_targets(root)?;
    resolve_plan_with_targets(raw_passes.as_deref(), root, &pass_targets)
}

fn resolve_plan_with_targets(
    raw_passes: Option<&[String]>,
    root: &Path,
    pass_targets: &PassTargets,
) -> Result<TestPlan> {
    let Some(raw_passes) = raw_passes else {
        check_all_pass_registrations(root, pass_targets)?;
        let wsl2_targets = pass_targets
            .values()
            .flatten()
            .filter(|target| is_wsl2_target(&target.name))
            .map(|target| target.name.clone())
            .collect();
        return Ok(TestPlan::full(wsl2_targets));
    };

    let passes = resolve_pass_names(raw_passes, pass_targets)?;
    let mut targets = Vec::new();
    let mut wsl2_targets = Vec::new();
    for pass in &passes {
        let pass_targets_for = pass_targets
            .get(pass)
            .with_context(|| format!("Pass `{pass}` 没有已注册的测试 target"))?;
        ensure!(
            !pass_targets_for.is_empty(),
            "Pass `{pass}` 没有已注册的测试 target"
        );
        check_pass_registration(root, pass, pass_targets_for)?;
        for target in pass_targets_for {
            if is_wsl2_target(&target.name) {
                wsl2_targets.push(target.name.clone());
            } else {
                targets.push(target.name.clone());
            }
        }
    }

    ensure!(!targets.is_empty(), "选中的 Pass 没有可执行的测试 target");
    let test_args = build_test_args(&targets);
    let wsl2_test_args = build_test_args(&wsl2_targets);
    Ok(TestPlan {
        scoped: true,
        passes,
        targets,
        test_args,
        wsl2_targets,
        wsl2_test_args,
        wsl2_scoped: true,
    })
}

fn parse_test_passes(message: &str) -> Result<Option<Vec<String>>> {
    let mut passes: Vec<String> = Vec::new();
    let mut found = false;
    let mut cursor = 0usize;

    while let Some(rel) = message[cursor..].find(MARKER) {
        let after = cursor + rel + MARKER.len();
        let rest = &message[after..];
        let is_boundary = rest.is_empty()
            || rest.starts_with(']')
            || rest.chars().next().is_some_and(char::is_whitespace);
        if !is_boundary {
            cursor = after;
            continue;
        }

        let Some(close_rel) = rest.find(']') else {
            bail!("{MARKER} 标记缺少结尾 `]`");
        };
        let inner = rest[..close_rel].trim();
        if inner.is_empty() {
            bail!("{MARKER}] 标记不能为空");
        }
        found = true;
        for raw in inner.split(',') {
            let name = raw.trim();
            if name.is_empty() {
                bail!("{MARKER} ...] 标记包含空 Pass 名");
            }
            if !passes.iter().any(|pass| pass == name) {
                passes.push(name.to_owned());
            }
        }
        cursor = after + close_rel + 1;
    }

    Ok(found.then_some(passes))
}

fn resolve_pass_names(raw_passes: &[String], available: &PassTargets) -> Result<Vec<String>> {
    let mut selected = Vec::new();
    let mut seen = BTreeSet::new();

    for raw in raw_passes {
        let canonical = if available.contains_key(raw) {
            Some(raw.clone())
        } else {
            PASS_ALIASES
                .iter()
                .find(|(alias, _)| alias == raw)
                .map(|(_, canonical)| (*canonical).to_owned())
                .filter(|canonical| available.contains_key(canonical))
        };
        let Some(canonical) = canonical else {
            let available_names: Vec<&str> = available.keys().map(String::as_str).collect();
            let aliases: Vec<String> = PASS_ALIASES
                .iter()
                .map(|(alias, canonical)| format!("{alias}={canonical}"))
                .collect();
            bail!(
                "未知 Pass `{raw}`；可用 Pass: {}（短名: {}）",
                available_names.join(", "),
                aliases.join(", ")
            );
        };
        if seen.insert(canonical.clone()) {
            selected.push(canonical);
        }
    }

    Ok(selected)
}

fn build_test_args(targets: &[String]) -> String {
    targets
        .iter()
        .map(|target| format!("--test {target}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// WSL2 交叉测试目标名带固定中缀，用于与普通平台测试拆分。
fn is_wsl2_target(name: &str) -> bool {
    name.contains("_cargo_cross_windows_wsl2_")
}

fn load_pass_targets(root: &Path) -> Result<PassTargets> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| env!("CARGO").into());
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(root.join("Cargo.toml"))
        .output()
        .context("调用 cargo metadata 失败")?;
    if !output.status.success() {
        bail!(
            "cargo metadata 失败 (status={}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let metadata: Value =
        serde_json::from_slice(&output.stdout).context("解析 cargo metadata JSON 失败")?;
    parse_pass_targets(&metadata, root)
}

fn parse_pass_targets(metadata: &Value, fallback_root: &Path) -> Result<PassTargets> {
    let workspace_root = metadata
        .get("workspace_root")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .unwrap_or_else(|| fallback_root.to_path_buf());
    let packages = metadata
        .get("packages")
        .and_then(Value::as_array)
        .context("cargo metadata 缺少 packages 数组")?;

    let mut pass_targets: PassTargets = BTreeMap::new();
    for package in packages {
        let Some(targets) = package.get("targets").and_then(Value::as_array) else {
            continue;
        };
        for target in targets {
            let kinds = target
                .get("kind")
                .and_then(Value::as_array)
                .context("cargo metadata target 缺少 kind 数组")?;
            if !kinds.iter().any(|kind| kind.as_str() == Some("test")) {
                continue;
            }

            let name = target
                .get("name")
                .and_then(Value::as_str)
                .context("test target 缺少 name")?;
            ensure_safe_target_name(name)?;

            let src_path = target
                .get("src_path")
                .and_then(Value::as_str)
                .context("test target 缺少 src_path")?;
            let Ok(relative) = Path::new(src_path).strip_prefix(&workspace_root) else {
                continue;
            };
            let components: Vec<String> = relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect();
            if components.first().map(String::as_str) != Some("tests")
                || components.get(1).map(String::as_str) != Some("passes")
            {
                continue;
            }
            ensure!(
                components.len() == 4
                    && components[3].starts_with("test_")
                    && components[3].ends_with(".rs"),
                "tests/passes 下的测试 target 路径不符合约定: {}",
                relative.display()
            );

            let pass = components[2].clone();
            let path = PathBuf::from(&components[0])
                .join(&components[1])
                .join(&pass)
                .join(&components[3]);
            pass_targets.entry(pass).or_default().push(TestTarget {
                name: name.to_owned(),
                path,
            });
        }
    }

    for targets in pass_targets.values_mut() {
        targets.sort_by(|a, b| a.name.cmp(&b.name));
        targets.dedup_by(|a, b| a.name == b.name && a.path == b.path);
    }
    Ok(pass_targets)
}

fn ensure_safe_target_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')),
        "非法 test target 名称: {name:?}"
    );
    Ok(())
}

fn check_pass_registration(root: &Path, pass: &str, targets: &[TestTarget]) -> Result<()> {
    let registered: BTreeSet<PathBuf> = targets.iter().map(|target| target.path.clone()).collect();
    let dir = root.join("tests").join("passes").join(pass);
    let entries =
        fs::read_dir(&dir).with_context(|| format!("无法读取 Pass 测试目录 {}", dir.display()))?;
    let mut on_disk = BTreeSet::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("读取 {} 失败", dir.display()))?;
        let file_type = entry.file_type()?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if file_type.is_file() && name.starts_with("test_") && name.ends_with(".rs") {
            on_disk.insert(Path::new("tests").join("passes").join(pass).join(name));
        }
    }
    validate_registration_sets(pass, &registered, &on_disk)
}

fn discover_pass_dirs(root: &Path) -> Result<BTreeSet<String>> {
    let dir = root.join("tests").join("passes");
    let entries = fs::read_dir(&dir)
        .with_context(|| format!("无法读取 Pass 测试根目录 {}", dir.display()))?;
    let mut passes = BTreeSet::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("读取 {} 失败", dir.display()))?;
        if entry.file_type()?.is_dir() {
            passes.insert(entry.file_name().to_string_lossy().into_owned());
        }
    }
    Ok(passes)
}

fn check_all_pass_registrations(root: &Path, pass_targets: &PassTargets) -> Result<()> {
    let mut passes = discover_pass_dirs(root)?;
    passes.extend(pass_targets.keys().cloned());
    for pass in passes {
        let targets = pass_targets.get(&pass).map(Vec::as_slice).unwrap_or(&[]);
        check_pass_registration(root, &pass, targets)?;
        ensure!(!targets.is_empty(), "Pass `{pass}` 没有已注册的测试 target");
    }
    Ok(())
}

fn validate_registration_sets(
    pass: &str,
    registered: &BTreeSet<PathBuf>,
    on_disk: &BTreeSet<PathBuf>,
) -> Result<()> {
    let unregistered: Vec<String> = on_disk
        .difference(registered)
        .map(|path| path.display().to_string())
        .collect();
    let missing_files: Vec<String> = registered
        .difference(on_disk)
        .map(|path| path.display().to_string())
        .collect();
    if unregistered.is_empty() && missing_files.is_empty() {
        return Ok(());
    }
    let mut message = format!("Pass `{pass}` 的测试文件与 Cargo.toml 注册不一致");
    if !unregistered.is_empty() {
        message.push_str(&format!(
            "\n  未注册的测试文件: {}",
            unregistered.join(", ")
        ));
    }
    if !missing_files.is_empty() {
        message.push_str(&format!(
            "\n  已注册但文件不存在: {}",
            missing_files.join(", ")
        ));
    }
    bail!(message);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(name: &str, pass: &str, file: &str) -> TestTarget {
        TestTarget {
            name: name.to_owned(),
            path: Path::new("tests").join("passes").join(pass).join(file),
        }
    }

    fn fixture_pass_targets() -> PassTargets {
        BTreeMap::from([
            (
                "basic_block_split".to_owned(),
                vec![
                    target(
                        "basic_block_split_cargo_e2e",
                        "basic_block_split",
                        "test_cargo_e2e.rs",
                    ),
                    target(
                        "basic_block_split_ir_split",
                        "basic_block_split",
                        "test_ir_split.rs",
                    ),
                ],
            ),
            (
                "remove_leak".to_owned(),
                vec![target(
                    "remove_leak_ir_scrub",
                    "remove_leak",
                    "test_ir_scrub.rs",
                )],
            ),
        ])
    }

    #[test]
    fn parses_test_passes_marker() {
        assert_eq!(parse_test_passes("feat: plain message").unwrap(), None);
        assert_eq!(
            parse_test_passes("fix: x\n\n[TEST_PASSES remove_leak]\n").unwrap(),
            Some(vec!["remove_leak".to_owned()])
        );
        assert_eq!(
            parse_test_passes("fix: x [TEST_PASSES remove_leak, basic_block_split]").unwrap(),
            Some(vec![
                "remove_leak".to_owned(),
                "basic_block_split".to_owned()
            ])
        );
        assert_eq!(
            parse_test_passes("[TEST_PASSES rl,remove_leak] [TEST_PASSES bbs]").unwrap(),
            Some(vec![
                "rl".to_owned(),
                "remove_leak".to_owned(),
                "bbs".to_owned()
            ])
        );
        assert_eq!(
            parse_test_passes("prefix [TEST_PASSESx] suffix").unwrap(),
            None
        );
    }

    #[test]
    fn rejects_malformed_marker() {
        assert!(parse_test_passes("[TEST_PASSES remove_leak").is_err());
        assert!(parse_test_passes("[TEST_PASSES ]").is_err());
        assert!(parse_test_passes("[TEST_PASSES remove_leak,]").is_err());
        assert!(parse_test_passes("[TEST_PASSES ,remove_leak]").is_err());
    }

    #[test]
    fn parses_pass_targets_from_metadata() {
        let metadata: Value = serde_json::from_str(
            r#"{
                "workspace_root": "/repo",
                "packages": [{
                    "targets": [
                        {"name": "albedollvm", "kind": ["cdylib"], "src_path": "/repo/src/lib.rs"},
                        {"name": "remove_leak_ir_scrub", "kind": ["test"], "src_path": "/repo/tests/passes/remove_leak/test_ir_scrub.rs"},
                        {"name": "remove_leak_cargo_e2e", "kind": ["test"], "src_path": "/repo/tests/passes/remove_leak/test_cargo_e2e.rs"},
                        {"name": "toolchain_rules", "kind": ["test"], "src_path": "/repo/tests/toolchain_rules.rs"}
                    ]
                }]
            }"#,
        )
        .unwrap();
        let targets = parse_pass_targets(&metadata, Path::new("/repo")).unwrap();
        assert_eq!(targets.len(), 1);
        let remove_leak = &targets["remove_leak"];
        assert_eq!(
            remove_leak
                .iter()
                .map(|target| target.name.as_str())
                .collect::<Vec<_>>(),
            vec!["remove_leak_cargo_e2e", "remove_leak_ir_scrub"]
        );
    }

    #[test]
    fn rejects_unexpected_path_under_tests_passes() {
        let metadata: Value = serde_json::from_str(
            r#"{
                "workspace_root": "/repo",
                "packages": [{
                    "targets": [
                        {"name": "nested", "kind": ["test"], "src_path": "/repo/tests/passes/remove_leak/nested/test_x.rs"}
                    ]
                }]
            }"#,
        )
        .unwrap();
        assert!(parse_pass_targets(&metadata, Path::new("/repo")).is_err());
    }

    #[test]
    fn resolves_aliases_and_deduplicates() {
        let targets = fixture_pass_targets();
        let raw = vec![
            "rl".to_owned(),
            "remove_leak".to_owned(),
            "basic_block_split".to_owned(),
        ];
        assert_eq!(
            resolve_pass_names(&raw, &targets).unwrap(),
            vec!["remove_leak", "basic_block_split"]
        );
        assert!(resolve_pass_names(&["unknown".to_owned()], &targets).is_err());
    }

    #[test]
    fn builds_test_args_in_pass_order() {
        let targets = fixture_pass_targets();
        let passes = resolve_pass_names(&["rl".to_owned(), "bbs".to_owned()], &targets).unwrap();
        let mut selected = Vec::new();
        for pass in &passes {
            selected.extend(targets[pass].iter().map(|target| target.name.clone()));
        }
        assert_eq!(
            build_test_args(&selected),
            "--test remove_leak_ir_scrub \
             --test basic_block_split_cargo_e2e \
             --test basic_block_split_ir_split"
        );
    }

    #[test]
    fn validates_registration_sets() {
        let pass = "remove_leak";
        let registered = BTreeSet::from([Path::new("tests")
            .join("passes")
            .join(pass)
            .join("test_a.rs")]);
        assert!(validate_registration_sets(pass, &registered, &registered).is_ok());

        let on_disk = BTreeSet::from([
            Path::new("tests")
                .join("passes")
                .join(pass)
                .join("test_a.rs"),
            Path::new("tests")
                .join("passes")
                .join(pass)
                .join("test_b.rs"),
        ]);
        let err = validate_registration_sets(pass, &registered, &on_disk).unwrap_err();
        assert!(err.to_string().contains("未注册"));
        let err = validate_registration_sets(pass, &on_disk, &registered).unwrap_err();
        assert!(err.to_string().contains("不存在"));
    }

    struct TempRepo {
        root: PathBuf,
    }

    impl TempRepo {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("albedollvm_xtask_ci_{}_{name}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("tests/passes")).unwrap();
            Self { root }
        }

        fn write_pass_test(&self, pass: &str, file: &str) {
            let dir = self.root.join("tests").join("passes").join(pass);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(file), "// test\n").unwrap();
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn full_plan_checks_all_pass_registrations() {
        let repo = TempRepo::new("full_plan");
        repo.write_pass_test("alpha", "test_ok.rs");
        let targets = BTreeMap::from([(
            "alpha".to_owned(),
            vec![target("alpha_ir_ok", "alpha", "test_ok.rs")],
        )]);
        let plan = resolve_plan_with_targets(None, &repo.root, &targets).unwrap();
        assert_eq!(plan, TestPlan::full(Vec::new()));

        repo.write_pass_test("alpha", "test_unregistered.rs");
        let err = resolve_plan_with_targets(None, &repo.root, &targets).unwrap_err();
        assert!(err.to_string().contains("未注册"));

        let missing_repo = TempRepo::new("full_plan_missing");
        fs::create_dir_all(missing_repo.root.join("tests/passes/alpha")).unwrap();
        let missing_targets = BTreeMap::from([(
            "alpha".to_owned(),
            vec![target("alpha_ir_gone", "alpha", "test_gone.rs")],
        )]);
        let err =
            resolve_plan_with_targets(None, &missing_repo.root, &missing_targets).unwrap_err();
        assert!(err.to_string().contains("不存在"));
    }

    #[test]
    fn dynamic_discovery_detects_unregistered_dirs_and_missing_targets() {
        let repo = TempRepo::new("dynamic_dir");
        repo.write_pass_test("alpha", "test_ok.rs");
        repo.write_pass_test("beta", "test_extra.rs");
        let targets = BTreeMap::from([(
            "alpha".to_owned(),
            vec![target("alpha_ir_ok", "alpha", "test_ok.rs")],
        )]);
        let err = check_all_pass_registrations(&repo.root, &targets).unwrap_err();
        let message = err.to_string();
        assert!(message.contains("beta"));
        assert!(message.contains("未注册"));

        let repo_missing_file = TempRepo::new("dynamic_missing_file");
        repo_missing_file.write_pass_test("alpha", "test_ok.rs");
        let targets = BTreeMap::from([(
            "alpha".to_owned(),
            vec![target("alpha_ir_gone", "alpha", "test_gone.rs")],
        )]);
        let err = check_all_pass_registrations(&repo_missing_file.root, &targets).unwrap_err();
        assert!(err.to_string().contains("不存在"));

        let repo_missing_dir = TempRepo::new("dynamic_missing_dir");
        let ghost_targets = BTreeMap::from([(
            "ghost".to_owned(),
            vec![target("ghost_ir_x", "ghost", "test_x.rs")],
        )]);
        let err = check_all_pass_registrations(&repo_missing_dir.root, &ghost_targets).unwrap_err();
        assert!(err.to_string().contains("无法读取 Pass 测试目录"));
    }

    #[test]
    fn repository_pass_targets_are_registered() {
        let root = workspace_root();
        let targets = load_pass_targets(&root).unwrap();
        let pass_dirs = discover_pass_dirs(&root).unwrap();
        assert!(!pass_dirs.is_empty(), "tests/passes 下未发现任何 Pass 目录");
        check_all_pass_registrations(&root, &targets).unwrap();
    }

    #[test]
    fn full_plan_outputs_no_test_args() {
        let content = format_github_output(&TestPlan::full(Vec::new()));
        assert_eq!(
            content,
            "scoped=false\npasses=\ntest_args=\nwsl2_test_args=\nwsl2_scoped=false\n"
        );
    }

    #[test]
    fn splits_wsl2_targets_from_regular_targets() {
        let repo = TempRepo::new("wsl2_split");
        repo.write_pass_test("alpha", "test_e2e.rs");
        repo.write_pass_test(
            "alpha",
            "test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_stress.rs",
        );
        let targets = BTreeMap::from([(
            "alpha".to_owned(),
            vec![
                target("alpha_cargo_e2e", "alpha", "test_e2e.rs"),
                target(
                    "alpha_cargo_cross_windows_wsl2_x86_64_pc_windows_gnu_stress",
                    "alpha",
                    "test_cargo_cross_windows_wsl2_x86_64-pc-windows-gnu_stress.rs",
                ),
            ],
        )]);

        let plan =
            resolve_plan_with_targets(Some(&["alpha".to_owned()]), &repo.root, &targets).unwrap();
        assert_eq!(plan.test_args, "--test alpha_cargo_e2e");
        assert_eq!(
            plan.wsl2_test_args,
            "--test alpha_cargo_cross_windows_wsl2_x86_64_pc_windows_gnu_stress"
        );

        let full = resolve_plan_with_targets(None, &repo.root, &targets).unwrap();
        assert_eq!(
            full.wsl2_test_args,
            "--test alpha_cargo_cross_windows_wsl2_x86_64_pc_windows_gnu_stress"
        );
    }
}
