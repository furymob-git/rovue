//! Project diagnostics: the single source of truth for "is this configuration
//! sane?".
//!
//! `rovue check`, CI and the VS Code extension all consume the same report, so
//! the editor can never disagree with the CLI. Nothing here talks to Studio:
//! every check is answered from the config file, the filesystem and the
//! reflection database.

use crate::config::{
    normalize_config_path, normalize_roblox_path, RovueConfig, Scope, CURRENT_SCHEMA_VERSION,
};
use crate::{Result, RovueError};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// How loudly a diagnostic speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

/// One problem, with a stable code and enough text to fix it without reading
/// the documentation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    pub message: String,
    /// File the diagnostic belongs to, relative to the project root.
    pub path: String,
    /// Literal text the editor can locate to place a squiggle. Optional, because
    /// not every diagnostic belongs to a specific token.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
}

impl Diagnostic {
    pub fn error(code: &str, path: &str, message: impl Into<String>) -> Self {
        Self::new(code, Severity::Error, path, message)
    }

    pub fn warning(code: &str, path: &str, message: impl Into<String>) -> Self {
        Self::new(code, Severity::Warning, path, message)
    }

    pub fn info(code: &str, path: &str, message: impl Into<String>) -> Self {
        Self::new(code, Severity::Info, path, message)
    }

    fn new(code: &str, severity: Severity, path: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            severity,
            message: message.into(),
            path: path.to_string(),
            anchor: None,
        }
    }

    pub fn with_anchor(mut self, anchor: &str) -> Self {
        self.anchor = Some(anchor.to_string());
        self
    }
}

/// The full result of checking one project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    pub schema_version: u32,
    pub diagnostics: Vec<Diagnostic>,
}

impl CheckReport {
    pub fn new(schema_version: u32) -> Self {
        Self {
            schema_version,
            diagnostics: Vec::new(),
        }
    }

    pub fn push(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    pub fn error_count(&self) -> usize {
        self.count(Severity::Error)
    }

    pub fn warning_count(&self) -> usize {
        self.count(Severity::Warning)
    }

    pub fn info_count(&self) -> usize {
        self.count(Severity::Info)
    }

    fn count(&self, severity: Severity) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == severity)
            .count()
    }

    /// A project is valid when nothing is an error. `strict` promotes warnings,
    /// which is what `--strict` and CI use.
    pub fn is_valid(&self, strict: bool) -> bool {
        if strict {
            self.diagnostics
                .iter()
                .all(|diagnostic| diagnostic.severity == Severity::Info)
        } else {
            self.error_count() == 0
        }
    }

    /// Stable order: file, then code, then message.
    pub fn sorted(mut self) -> Self {
        self.diagnostics.sort_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then_with(|| left.code.cmp(&right.code))
                .then_with(|| left.message.cmp(&right.message))
        });
        self
    }

    pub fn to_json(&self, strict: bool) -> serde_json::Value {
        serde_json::json!({
            "status": if self.is_valid(strict) { "valid" } else { "invalid" },
            "schemaVersion": self.schema_version,
            "counts": {
                "errors": self.error_count(),
                "warnings": self.warning_count(),
                "infos": self.info_count(),
            },
            "diagnostics": self.diagnostics,
        })
    }
}

/// The spellings `rovue fmt` writes. Only these are offered as "did you mean"
/// suggestions, so a typo never gets pointed at a deprecated alias.
const CANONICAL_KEYS: &[&str] = &[
    "name",
    "version",
    "root",
    "port",
    "place_id",
    "mode",
    "priority",
    "sync_roots",
    "reconcile",
    "watch",
    "tree",
    "rules",
];

/// Keys accepted at the top level of `rovue.yaml`, including every alias that
/// still parses. Anything else is `RV002`.
const CONFIG_KEYS: &[&str] = &[
    // Accepted on read, never written: `rovue init` and `rovue fmt --migrate`
    // leave it out.
    "schemaVersion",
    "name",
    "version",
    "root",
    "port",
    "place_id",
    "placeId",
    "mode",
    "priority",
    "sync_roots",
    "syncRoots",
    "reconcile",
    "watch",
    "tree",
    "rules",
    // Pre-v1 spellings, accepted on read.
    "sync_mode",
    "sync",
];

const CONFIG_FILE: &str = "rovue.yaml";

/// The `schemaVersion` literally written in `rovue.yaml`, when it is an integer.
///
/// `load_from_dir` refuses a version newer than the binary, so `check_project`
/// reads it from the raw file to still describe that refusal as `RV001`.
fn declared_schema_version(project_dir: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(project_dir.join(CONFIG_FILE)).ok()?;
    let value: serde_yaml::Value = serde_yaml::from_str(&text).ok()?;
    value
        .get("schemaVersion")
        .and_then(serde_yaml::Value::as_u64)
        .map(|version| version as u32)
}

/// Directories never worth walking while checking a project.
fn skipped_directory(name: &str) -> bool {
    matches!(
        name,
        ".git" | ".vscode" | ".rovue" | "node_modules" | "target" | "dist" | "build" | "bin"
    ) || name.starts_with('.')
}

struct ProjectFiles {
    /// Project-root-relative paths, `/` separated.
    paths: BTreeSet<String>,
    truncated: bool,
}

fn collect_project_files(root: &Path, limit: usize) -> ProjectFiles {
    let mut files = ProjectFiles {
        paths: BTreeSet::new(),
        truncated: false,
    };

    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if path.is_dir() {
                if !skipped_directory(&name) {
                    stack.push(path);
                }
                continue;
            }
            if files.paths.len() >= limit {
                files.truncated = true;
                return files;
            }
            if let Ok(relative) = path.strip_prefix(root) {
                files
                    .paths
                    .insert(normalize_config_path(&relative.display().to_string()));
            }
        }
    }

    files
}

/// Small Levenshtein distance used for "did you mean" suggestions.
fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0_usize; right.len() + 1];

    for (i, left_char) in left.iter().enumerate() {
        current[0] = i + 1;
        for (j, right_char) in right.iter().enumerate() {
            let cost = usize::from(left_char != right_char);
            current[j + 1] = (previous[j] + cost)
                .min(previous[j + 1] + 1)
                .min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }

    previous[right.len()]
}

fn closest_key(key: &str, candidates: &[&str]) -> Option<String> {
    let lowered = key.to_lowercase();
    candidates
        .iter()
        .map(|candidate| {
            (
                *candidate,
                edit_distance(&lowered, &candidate.to_lowercase()),
            )
        })
        .filter(|(_, distance)| *distance <= 3)
        .min_by_key(|(candidate, distance)| (*distance, *candidate))
        .map(|(candidate, _)| candidate.to_string())
}

/// True when a segment could be a Roblox instance name.
fn is_valid_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 100
        && !segment.contains(['/', '\\', ':', '"', '<', '>', '|', '?', '*'])
        && segment.trim() == segment
        && !segment.ends_with('.')
}

fn check_config_shape(value: &serde_yaml::Value, report: &mut CheckReport) {
    let Some(mapping) = value.as_mapping() else {
        report.push(
            Diagnostic::error(
                "RV009",
                CONFIG_FILE,
                "rovue.yaml must contain a mapping of keys, not a list or a scalar.",
            )
            .with_anchor("rovue.yaml"),
        );
        return;
    };

    for key in mapping.keys() {
        let Some(key) = key.as_str() else {
            continue;
        };
        if CONFIG_KEYS.contains(&key) {
            continue;
        }
        let suggestion = closest_key(key, CANONICAL_KEYS)
            .map(|closest| format!(" Did you mean '{closest}'?"))
            .unwrap_or_default();
        report.push(
            Diagnostic::warning(
                "RV002",
                CONFIG_FILE,
                format!("Unknown key '{key}' is ignored.{suggestion}"),
            )
            // The anchor includes the colon so the editor cannot land on the
            // same word inside a comment.
            .with_anchor(&format!("{key}:")),
        );
    }

    for (legacy, replacement) in [("sync", "tree"), ("sync_mode", "mode")] {
        if mapping.contains_key(legacy) {
            report.push(
                Diagnostic::warning(
                    "RV003",
                    CONFIG_FILE,
                    format!(
                        "'{legacy}:' is the pre-1.0 spelling of '{replacement}'. Run `rovue fmt --migrate` to rewrite it."
                    ),
                )
                .with_anchor(&format!("{legacy}:")),
            );
        }
    }
}

/// `project_has_content` suppresses the "this rule matches nothing" warnings on
/// a project that has not been written to yet: a freshly initialized project is
/// not a mistake.
fn check_tree_rules(
    project_dir: &Path,
    config: &RovueConfig,
    project_has_content: bool,
    report: &mut CheckReport,
) {
    use crate::reflection::ReflectionEngine;

    // A missing `tree:` is not a problem: falling back to the whole DataModel is
    // a legitimate way to say "sync everything", so the default rules are
    // validated like any other rules and never reported on their own.
    let rules = config.effective_tree_rules();
    let mut seen: BTreeMap<String, String> = BTreeMap::new();

    for (index, rule) in rules.iter().enumerate() {
        let anchor = rule
            .name
            .clone()
            .unwrap_or_else(|| rule.src.display().to_string());
        let where_ = format!("tree[{index}]");
        let target = rule.target.trim();
        // Targets are Roblox paths, so `game.Foo.Bar` splits on dots.
        let normalized = normalize_roblox_path(target);

        // RV010: the target has to look like a DataModel path.
        if target.is_empty() || normalized.is_empty() || normalized == "game" {
            if normalized != "game" {
                report.push(
                    Diagnostic::error(
                        "RV010",
                        CONFIG_FILE,
                        format!("{where_} has no 'target:'. Use 'game.<Service>[.<Child>]'."),
                    )
                    .with_anchor(&anchor),
                );
            }
        } else {
            let segments: Vec<&str> = normalized.split('/').collect();
            if let Some(bad) = segments.iter().find(|segment| !is_valid_segment(segment)) {
                report.push(
                    Diagnostic::error(
                        "RV010",
                        CONFIG_FILE,
                        format!("{where_}.target '{target}' contains '{bad}', which is not a valid Roblox instance name."),
                    )
                    .with_anchor(target),
                );
            } else if !ReflectionEngine::is_valid_class_name(segments[0]) {
                let suggestion = closest_key(
                    segments[0],
                    &[
                        "Workspace",
                        "ReplicatedStorage",
                        "ServerScriptService",
                        "StarterGui",
                    ],
                )
                .map(|closest| format!(" Did you mean '{closest}'?"))
                .unwrap_or_default();
                report.push(
                    Diagnostic::error(
                        "RV010",
                        CONFIG_FILE,
                        format!(
                            "{where_}.target '{target}' does not resolve: '{0}' is not a Roblox class.{suggestion}",
                            segments[0]
                        ),
                    )
                    .with_anchor(target),
                );
            }
        }

        // RV020 / RV012: two rules on the same source.
        let src = normalize_config_path(&rule.src.display().to_string());
        if let Some(previous) = seen.get(&src) {
            if previous != &rule.target {
                report.push(
                    Diagnostic::error(
                        "RV020",
                        CONFIG_FILE,
                        format!(
                            "Two rules claim '{}' with different targets ('{previous}' and '{}'). Keep one.",
                            if src.is_empty() { "." } else { &src },
                            rule.target
                        ),
                    )
                    .with_anchor(target),
                );
            }
        } else {
            seen.insert(src.clone(), rule.target.clone());
        }

        for (other_index, other) in rules.iter().enumerate() {
            if other_index == index {
                continue;
            }
            let other_src = normalize_config_path(&other.src.display().to_string());
            if src.is_empty() || other_src.is_empty() || src == other_src {
                continue;
            }
            if other_src.starts_with(&format!("{src}/")) && other_src.len() > src.len() {
                report.push(
                    Diagnostic::warning(
                        "RV012",
                        CONFIG_FILE,
                        format!(
                            "{where_}.src '{src}' also matches tree[{other_index}] ('{other_src}'). The longest matching prefix wins.",
                        ),
                    )
                    .with_anchor(&anchor),
                );
            }
        }

        // RV011: the source has to exist for the rule to do anything.
        let source_dir = project_dir.join(&rule.src);
        if !source_dir.exists() && project_has_content && !src.is_empty() && src != "." {
            report.push(
                Diagnostic::warning(
                    "RV011",
                    CONFIG_FILE,
                    format!(
                        "{where_}.src '{}' does not exist, so this rule matches nothing.",
                        rule.src.display()
                    ),
                )
                .with_anchor(&anchor),
            );
        }
    }

    for (index, rule) in config.rules.iter().enumerate() {
        if rule.pattern.trim().is_empty() {
            report.push(
                Diagnostic::error(
                    "RV021",
                    CONFIG_FILE,
                    format!(
                        "rules[{index}] has an empty 'match:'. Remove it or give it a pattern."
                    ),
                )
                .with_anchor("match"),
            );
        }
        if rule.mode.is_some() || rule.ownership.is_some() || rule.ignore.is_excluded() {
            continue;
        }
        report.push(
            Diagnostic::warning(
                "RV022",
                CONFIG_FILE,
                format!(
                    "rules[{index}] ('{}') sets nothing. Add 'mode:', 'ownership:' or 'ignore:'.",
                    rule.pattern
                ),
            )
            .with_anchor(&rule.pattern),
        );
    }
}

fn check_ignore_patterns(config: &RovueConfig, files: &ProjectFiles, report: &mut CheckReport) {
    for pattern in &config.watch.ignore {
        if pattern.trim().is_empty() {
            report.push(
                Diagnostic::warning(
                    "RV090",
                    CONFIG_FILE,
                    "watch.ignore contains an empty pattern.".to_string(),
                )
                .with_anchor("ignore"),
            );
            continue;
        }
        let matches = files
            .paths
            .iter()
            .any(|path| crate::glob::glob_match(pattern, path));
        if !matches {
            report.push(
                Diagnostic::warning(
                    "RV090",
                    CONFIG_FILE,
                    format!("watch.ignore pattern '{pattern}' matches nothing."),
                )
                .with_anchor(pattern),
            );
        }
    }
}

fn check_unowned_paths(config: &RovueConfig, files: &ProjectFiles, report: &mut CheckReport) {
    // Only a project that wrote its own rules can have unowned files: without
    // `tree:`, the default rules own the main services, so every file is owned.
    if !config.has_explicit_tree() || config.effective_tree_rules().is_empty() {
        return;
    }

    // Only the configured source root is project content: `rovue.yaml`,
    // `.gitignore` and friends at the top level are not "unowned", they are the
    // project itself.
    let root = normalize_config_path(&config.root.display().to_string());
    let root_prefix = format!("{root}/");

    let mut unowned: BTreeSet<String> = BTreeSet::new();
    for path in &files.paths {
        let stem = if root.is_empty() || root == "." {
            path.clone()
        } else if let Some(stem) = path.strip_prefix(&root_prefix) {
            stem.to_string()
        } else {
            // Outside the source root: not project content.
            continue;
        };
        if config.policy_for_disk_path(path).is_ignored() {
            continue;
        }
        if config.policy_for_disk_path(path).scope != Scope::Unowned {
            continue;
        }
        if let Some(top) = stem.split('/').next() {
            unowned.insert(if root.is_empty() || root == "." {
                top.to_string()
            } else {
                format!("{root}/{top}")
            });
        }
    }

    if unowned.is_empty() {
        return;
    }

    let listed: Vec<String> = unowned.iter().take(5).cloned().collect();
    let more = unowned.len().saturating_sub(listed.len());
    let suffix = if more == 0 {
        String::new()
    } else {
        format!(" (+{more} more)")
    };
    report.push(
        Diagnostic::warning(
            "RV030",
            CONFIG_FILE,
            format!(
                "Files outside every rule are never synced: {}{suffix}. Add a 'tree:' entry, or list them under 'watch.ignore' to silence this.",
                listed.join(", ")
            ),
        )
        .with_anchor("tree"),
    );
}

fn check_case_collisions(config: &RovueConfig, files: &ProjectFiles, report: &mut CheckReport) {
    // Group every file by its lowercase directory + name: two entries in one
    // group are one file on Windows and one instance in Studio.
    let mut by_lowercase: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for path in &files.paths {
        let (directory, name) = match path.rsplit_once('/') {
            Some((directory, name)) => (directory, name),
            None => ("", path.as_str()),
        };
        by_lowercase
            .entry(format!("{directory}/{}", name.to_lowercase()))
            .or_default()
            .insert(path.clone());
    }

    for (_, group) in by_lowercase {
        if group.len() < 2 {
            continue;
        }
        let names: Vec<&String> = group.iter().collect();
        if names
            .iter()
            .any(|name| config.policy_for_disk_path(name).is_ignored())
        {
            continue;
        }
        report.push(Diagnostic::error(
            "RV050",
            CONFIG_FILE,
            format!(
                "{} are the same file on Windows and would be one instance in Studio. Rename one.",
                names
                    .iter()
                    .map(|name| format!("'{name}'"))
                    .collect::<Vec<String>>()
                    .join(" and ")
            ),
        ));
    }
}

fn check_meta_files(
    project_dir: &Path,
    config: &RovueConfig,
    files: &ProjectFiles,
    report: &mut CheckReport,
) {
    for path in &files.paths {
        if !path.ends_with("meta.yaml") {
            continue;
        }
        if config.policy_for_disk_path(path).is_ignored() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(project_dir.join(path)) else {
            continue;
        };
        for diagnostic in crate::meta_check::validate_meta_text(path, &text) {
            report.push(diagnostic);
        }
    }
}

/// Check a project directory. The directory must hold a `rovue.yaml`; everything
/// else is optional.
pub fn check_project(project_dir: &Path) -> Result<CheckReport> {
    let config = match RovueConfig::load_from_dir(project_dir) {
        Ok(config) => config,
        // `load_from_dir` refuses a version it cannot understand so no command
        // reads the file under the wrong contract. `rovue check` is the one
        // caller that must still describe such a file, so it reports the
        // refusal as RV001 instead of as a bare load error.
        Err(error) => match declared_schema_version(project_dir) {
            Some(version) if version > CURRENT_SCHEMA_VERSION => {
                let mut report = CheckReport::new(version);
                report.push(
                    Diagnostic::error(
                        "RV001",
                        CONFIG_FILE,
                        format!(
                            "schemaVersion {} is newer than this Rovue understands ({}). Update Rovue or set 'schemaVersion: {}'.",
                            version, CURRENT_SCHEMA_VERSION, CURRENT_SCHEMA_VERSION
                        ),
                    )
                    .with_anchor("schemaVersion"),
                );
                return Ok(report);
            }
            _ => return Err(error),
        },
    };
    let mut report = CheckReport::new(config.schema_version);

    if config.schema_version > CURRENT_SCHEMA_VERSION {
        report.push(
            Diagnostic::error(
                "RV001",
                CONFIG_FILE,
                format!(
                    "schemaVersion {} is newer than this Rovue understands ({}). Update Rovue or set 'schemaVersion: {}'.",
                    config.schema_version, CURRENT_SCHEMA_VERSION, CURRENT_SCHEMA_VERSION
                ),
            )
            .with_anchor("schemaVersion"),
        );
    }

    if let Ok(text) = std::fs::read_to_string(project_dir.join(CONFIG_FILE)) {
        if let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(&text) {
            check_config_shape(&value, &mut report);
        }
    }

    let files = collect_project_files(project_dir, 20_000);
    // A project with nothing in it yet is not a broken project.
    let project_has_content = files.paths.iter().any(|path| {
        let policy = config.policy_for_disk_path(path);
        !policy.is_ignored() && policy.scope != Scope::Unowned
    });

    check_tree_rules(project_dir, &config, project_has_content, &mut report);

    if files.truncated {
        report.push(Diagnostic::info(
            "RV099",
            CONFIG_FILE,
            "Project is very large; only the first 20000 files were checked.",
        ));
    }
    check_ignore_patterns(&config, &files, &mut report);
    check_unowned_paths(&config, &files, &mut report);
    check_case_collisions(&config, &files, &mut report);
    check_meta_files(project_dir, &config, &files, &mut report);

    // A rule whose source exists but holds nothing is almost always a typo.
    for (index, rule) in config.effective_tree_rules().iter().enumerate() {
        let src = normalize_config_path(&rule.src.display().to_string());
        if src.is_empty() || src == "." {
            continue;
        }
        let source_dir = project_dir.join(&rule.src);
        if !source_dir.is_dir() {
            continue;
        }
        let has_content = files
            .paths
            .iter()
            .any(|path| path == &src || path.starts_with(&format!("{src}/")));
        if !has_content && project_has_content {
            report.push(
                Diagnostic::warning(
                    "RV091",
                    CONFIG_FILE,
                    format!("tree[{index}].src '{src}' exists but contains nothing to sync.",),
                )
                .with_anchor(&rule.src.display().to_string()),
            );
        }
    }

    Ok(report.sorted())
}

/// Load a project config or explain why it could not be loaded.
pub fn load_project(project_dir: &Path) -> Result<RovueConfig> {
    RovueConfig::load_from_dir(project_dir).map_err(|error| match error {
        RovueError::ConfigNotFound(path) => RovueError::Generic(format!(
            "No rovue.yaml in {path}. Run `rovue init` first, or pass --path."
        )),
        other => other,
    })
}

/// Helper for commands that need the project directory holding the config.
pub fn resolve_project_dir(explicit: Option<PathBuf>) -> Result<PathBuf> {
    let dir = explicit.unwrap_or_else(|| PathBuf::from("."));
    if dir.join(CONFIG_FILE).exists() {
        return Ok(dir);
    }
    // Walk up like git does, so `rovue check` works from any subdirectory.
    let absolute = std::fs::canonicalize(&dir).unwrap_or(dir);
    let mut current: Option<&Path> = Some(&absolute);
    while let Some(directory) = current {
        if directory.join(CONFIG_FILE).exists() {
            return Ok(directory.to_path_buf());
        }
        current = directory.parent();
    }
    Err(RovueError::ConfigNotFound(absolute.display().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn project(name: &str, config: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("rovue-check-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).expect("temp project");
        fs::write(root.join("rovue.yaml"), config).expect("config");
        for (path, contents) in files {
            let target = root.join(path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).expect("parent");
            }
            fs::write(target, contents).expect("file");
        }
        root
    }

    fn codes(report: &CheckReport) -> Vec<&str> {
        report
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect()
    }

    #[test]
    fn a_clean_project_reports_nothing() {
        let root = project(
            "clean",
            "schemaVersion: 1\nname: Clean\nroot: src\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );
        let report = check_project(&root).expect("check runs");
        assert_eq!(
            report.diagnostics,
            Vec::new(),
            "codes: {:?}",
            codes(&report)
        );
        assert!(report.is_valid(false));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unknown_keys_and_legacy_spellings_are_reported() {
        let root = project(
            "shape",
            // `syncRoots` is an accepted alias; `porrt` is a typo and must be
            // offered the canonical `port`.
            "name: Shape\nroot: src\nsyncRoots: false\nporrt: 7683\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );
        let report = check_project(&root).expect("check runs");
        let unknown: Vec<&Diagnostic> = report
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "RV002")
            .collect();
        assert_eq!(unknown.len(), 1, "got: {:?}", report.diagnostics);
        assert_eq!(unknown[0].anchor.as_deref(), Some("porrt:"));
        assert!(
            unknown[0].message.contains("Did you mean 'port'?"),
            "got: {}",
            unknown[0].message
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_legacy_sync_key_is_flagged_as_deprecated() {
        let root = project(
            "legacy",
            "name: Legacy\nroot: src\nsync:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );
        let report = check_project(&root).expect("check runs");
        let deprecated: Vec<&Diagnostic> = report
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "RV003")
            .collect();
        assert_eq!(deprecated.len(), 1, "codes: {:?}", codes(&report));
        assert_eq!(deprecated[0].anchor.as_deref(), Some("sync:"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_tree_is_a_valid_way_to_sync_everything() {
        // Mirroring the whole DataModel is a supported choice, so the fallback
        // must not be reported: nothing may nag a user who wants to sync it all.
        let root = project("no-tree", "name: NoTree\nroot: src\n", &[]);
        let report = check_project(&root).expect("check runs");
        assert!(
            report.diagnostics.is_empty(),
            "a project without `tree:` must check clean; codes: {:?}",
            codes(&report)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_typo_in_the_target_is_an_error_with_a_suggestion() {
        let root = project(
            "target",
            "root: src\ntree:\n  - src: src\n    target: game.Wrokspace\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );
        let report = check_project(&root).expect("check runs");
        let diagnostic = report
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "RV010")
            .expect("RV010");
        assert!(
            diagnostic.message.contains("Wrokspace"),
            "{}",
            diagnostic.message
        );
        assert_eq!(diagnostic.anchor.as_deref(), Some("game.Wrokspace"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn two_rules_claiming_one_source_is_an_error() {
        let root = project(
            "duplicate",
            "root: src\ntree:\n  - src: src\n    target: game.Workspace.Rovue\n  - src: src\n    target: game.ReplicatedStorage.Rovue\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );
        let report = check_project(&root).expect("check runs");
        assert!(
            codes(&report).contains(&"RV020"),
            "codes: {:?}",
            codes(&report)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unowned_files_and_dead_patterns_are_reported() {
        let root = project(
            "unowned",
            "root: src\ntree:\n  - src: src/app\n    target: game.ReplicatedStorage.App\nwatch:\n  ignore: [\"**/*.nope\"]\n",
            &[
                ("src/app/meta.yaml", "ClassName: Folder\n"),
                ("src/scratch/notes.txt", "hi\n"),
            ],
        );
        let report = check_project(&root).expect("check runs");
        let codes = codes(&report);
        assert!(codes.contains(&"RV030"), "codes: {codes:?}");
        assert!(codes.contains(&"RV090"), "codes: {codes:?}");
        assert!(
            report
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "RV030"
                    && diagnostic.message.contains("scratch")),
            "{:?}",
            report.diagnostics
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_newer_schema_version_is_refused() {
        let root = project(
            "future",
            "schemaVersion: 99\nroot: src\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );
        let report = check_project(&root).expect("check runs");
        assert_eq!(report.diagnostics[0].code, "RV001");
        assert!(!report.is_valid(false));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn meta_files_are_validated_through_the_same_report() {
        let root = project(
            "meta",
            "root: src\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[(
                "src/part/meta.yaml",
                "ClassName: Part\nProperties:\n  Anchorred: true\n",
            )],
        );
        let report = check_project(&root).expect("check runs");
        let diagnostic = report
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "RV016")
            .expect("RV016");
        assert_eq!(diagnostic.path, "src/part/meta.yaml");
        assert_eq!(diagnostic.anchor.as_deref(), Some("Anchorred"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn strict_mode_promotes_warnings_and_json_is_machine_readable() {
        // One synced file plus one file no rule owns: valid, but warned about.
        let root = project(
            "strict",
            "root: src\ntree:\n  - src: src/app\n    target: game.ReplicatedStorage.Shared\n",
            &[
                ("src/app/meta.yaml", "ClassName: Folder\n"),
                ("src/loose/notes.txt", "hello\n"),
            ],
        );
        let report = check_project(&root).expect("check runs");
        assert_eq!(report.warning_count(), 1, "{:?}", report.diagnostics);
        assert!(report.is_valid(false));
        assert!(!report.is_valid(true));

        let json = report.to_json(false);
        assert_eq!(json["status"], "valid");
        assert!(json["diagnostics"].is_array());
        assert_eq!(json["schemaVersion"], 1);
        let _ = fs::remove_dir_all(&root);
    }
}
