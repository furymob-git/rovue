//! Project diagnostics: the single source of truth for "is this configuration
//! sane?".
//!
//! `rovue check`, CI and the VS Code extension all consume the same report, so
//! the editor can never disagree with the CLI. Nothing here talks to Studio:
//! every check is answered from the config file, the filesystem and the
//! reflection database.

use crate::config::{normalize_config_path, normalize_roblox_path, RovueConfig, Scope};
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    pub diagnostics: Vec<Diagnostic>,
}

impl CheckReport {
    pub fn new() -> Self {
        Self::default()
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
/// suggestions.
const CANONICAL_KEYS: &[&str] = &[
    "$schema",
    "name",
    "version",
    "root",
    "port",
    "place_id",
    "mode",
    "priority",
    "sync_roots",
    "reconcile",
    "depth",
    "models",
    "watch",
    "defaults",
    "tree",
    "rules",
];

/// Keys accepted inside one `tree:` entry.
const TREE_RULE_KEYS: &[&str] = &[
    "name",
    "src",
    "target",
    "mode",
    "ownership",
    "ignore",
    "depth",
    "models",
    "priority",
];

/// Keys accepted inside one `rules:` entry.
const PATH_RULE_KEYS: &[&str] = &[
    "match",
    "mode",
    "ownership",
    "ignore",
    "depth",
    "models",
    "priority",
];

const WATCH_KEYS: &[&str] = &["debounce", "ignore"];
const DEFAULTS_KEYS: &[&str] = &["strip", "onSync"];
const MODELS_KEYS: &[&str] = &["format", "write"];

/// The only keys accepted at the top level of `rovue.yaml`. Anything else is
/// `RV002`; there are no aliases to keep, because Rovue has never shipped a
/// file that used one.
const CONFIG_KEYS: &[&str] = CANONICAL_KEYS;

const CONFIG_FILE: &str = "rovue.yaml";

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

    report_unknown_keys(mapping, CONFIG_KEYS, report);

    // Nested blocks are checked with the same rule: an unknown key is a warning
    // with a suggestion, never a parse failure.
    for key in ["watch", "defaults"] {
        if let Some(nested) = mapping
            .get(serde_yaml::Value::String(key.to_string()))
            .and_then(serde_yaml::Value::as_mapping)
        {
            let allowed = if key == "watch" {
                WATCH_KEYS
            } else {
                DEFAULTS_KEYS
            };
            report_unknown_keys(nested, allowed, report);
        }
    }

    if let Some(models) = mapping.get(serde_yaml::Value::String("models".to_string())) {
        if let Some(models) = models.as_mapping() {
            report_unknown_keys(models, MODELS_KEYS, report);
        }
    }

    for (key, allowed) in [("tree", TREE_RULE_KEYS), ("rules", PATH_RULE_KEYS)] {
        let Some(entries) = mapping.get(serde_yaml::Value::String(key.to_string())) else {
            continue;
        };
        // Both `tree: [{...}]` and `tree: {...}` are accepted.
        match entries {
            serde_yaml::Value::Sequence(items) => {
                for item in items {
                    if let Some(item) = item.as_mapping() {
                        report_unknown_keys(item, allowed, report);
                        report_unknown_models(item, report);
                    }
                }
            }
            serde_yaml::Value::Mapping(item) => {
                report_unknown_keys(item, allowed, report);
                report_unknown_models(item, report);
            }
            _ => {}
        }
    }
}

/// Check the `models:` block of a tree or path rule.
fn report_unknown_models(mapping: &serde_yaml::Mapping, report: &mut CheckReport) {
    if let Some(models) = mapping
        .get(serde_yaml::Value::String("models".to_string()))
        .and_then(serde_yaml::Value::as_mapping)
    {
        report_unknown_keys(models, MODELS_KEYS, report);
    }
}

/// Report each key of `mapping` that is not in `allowed` as `RV002`.
fn report_unknown_keys(mapping: &serde_yaml::Mapping, allowed: &[&str], report: &mut CheckReport) {
    for key in mapping.keys() {
        let Some(key) = key.as_str() else {
            continue;
        };
        if allowed.contains(&key) {
            continue;
        }
        let suggestion = closest_key(key, allowed)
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

/// Validate packed model folders.
///
/// A folder with `pack.rbxm`/`pack.rbxmx` is one atomic instance: the file owns
/// the class, the properties and the subtree, and the folder owns the name. Any
/// other entry in that folder is content the sync engine will never see, which
/// is exactly what these diagnostics say out loud.
fn check_model_files(
    project_dir: &Path,
    config: &RovueConfig,
    files: &ProjectFiles,
    report: &mut CheckReport,
) {
    use crate::config::ModelWrite;
    use crate::model_file::{self, PackedModel};

    let mut by_dir: BTreeMap<String, Vec<(String, crate::config::ModelFormat)>> = BTreeMap::new();
    for path in &files.paths {
        let Some((directory, name)) = path.rsplit_once('/') else {
            continue;
        };
        let Some(extension) = name.split('.').nth(1) else {
            continue;
        };
        let stem = name.split('.').next().unwrap_or(name);
        if stem != model_file::MODEL_STEM {
            continue;
        }
        let format = if extension.eq_ignore_ascii_case("rbxm") {
            crate::config::ModelFormat::Rbxm
        } else if extension.eq_ignore_ascii_case("rbxmx") {
            crate::config::ModelFormat::Rbxmx
        } else {
            continue;
        };
        by_dir
            .entry(directory.to_string())
            .or_default()
            .push((name.to_string(), format));
    }

    for (directory, mut entries) in by_dir {
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        let absolute_dir = if directory.is_empty() {
            project_dir.to_path_buf()
        } else {
            project_dir.join(&directory)
        };
        let policy = config.policy_for_disk_path(&directory);

        if policy.models.is_none() {
            report.push(
                Diagnostic::warning(
                    "RV060",
                    CONFIG_FILE,
                    format!(
                        "'{directory}' holds a packed model but this scope disables models (`models: false`); the file is ignored."
                    ),
                )
                .with_anchor(&entries[0].0),
            );
            continue;
        }

        if entries.len() > 1 {
            report.push(
                Diagnostic::error(
                    "RV061",
                    CONFIG_FILE,
                    format!(
                        "'{directory}' holds both pack.rbxm and pack.rbxmx; keep one, or every run depends on which one is read first."
                    ),
                )
                .with_anchor(&entries[0].0),
            );
        }

        // Everything else in the folder is invisible to the sync engine.
        if let Ok(read) = std::fs::read_dir(&absolute_dir) {
            for entry in read.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if entries.iter().any(|(packed, _)| *packed == name) {
                    continue;
                }
                report.push(
                    Diagnostic::warning(
                        "RV063",
                        CONFIG_FILE,
                        format!(
                            "'{directory}/{name}' is ignored: a packed model folder holds only pack.rbxm or pack.rbxmx."
                        ),
                    )
                    .with_anchor(&name),
                );
            }
        }

        let (name, format) = &entries[0];
        match PackedModel::read(&absolute_dir, absolute_dir.join(name), *format) {
            Err(error) => report.push(
                Diagnostic::error(
                    "RV062",
                    CONFIG_FILE,
                    format!("Cannot read packed model '{directory}/{name}': {error}"),
                )
                .with_anchor(name),
            ),
            Ok(packed) => {
                if packed.roots().len() > 1 {
                    report.push(
                        Diagnostic::warning(
                            "RV061",
                            CONFIG_FILE,
                            format!(
                                "'{directory}/{name}' holds {} root instances; the folder is one instance, so only the first is used.",
                                packed.roots().len()
                            ),
                        )
                        .with_anchor(name),
                    );
                }
                if let Some(limit) = policy.depth {
                    let depth = instance_depth(&packed.dom, packed.root_ref);
                    if depth > limit {
                        report.push(
                            Diagnostic::warning(
                                "RV065",
                                CONFIG_FILE,
                                format!(
                                    "'{directory}/{name}' contains {depth} level(s) below the instance, but the rule manages {limit}; the file is atomic and keeps them."
                                ),
                            )
                            .with_anchor(name),
                        );
                    }
                }
            }
        }

        if config.mode == crate::config::SyncMode::ToDisk
            && policy
                .models
                .is_some_and(|models| models.write == ModelWrite::Never)
        {
            report.push(
                Diagnostic::warning(
                    "RV066",
                    CONFIG_FILE,
                    format!(
                        "`mode: toDisk` writes Studio changes to disk, but '{directory}' uses `models.write: never`; a pull will skip it."
                    ),
                )
                .with_anchor("models:"),
            );
        }
    }
}

/// Number of levels below `referent` (the root itself is 0).
fn instance_depth(dom: &rbx_dom_weak::WeakDom, referent: rbx_dom_weak::types::Ref) -> u32 {
    let Some(instance) = dom.get_by_ref(referent) else {
        return 0;
    };
    instance
        .children()
        .iter()
        .map(|child| 1 + instance_depth(dom, *child))
        .max()
        .unwrap_or(0)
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
    let config = RovueConfig::load_from_dir(project_dir)?;
    let mut report = CheckReport::new();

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
    check_model_files(project_dir, &config, &files, &mut report);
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
    fn a_packed_model_folder_is_validated_as_one_instance() {
        use rbx_dom_weak::{InstanceBuilder, WeakDom};

        let root = project(
            "packed-model",
            "root: src\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[],
        );
        let dir = root.join("src/Tool");
        fs::create_dir_all(&dir).unwrap();
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        dom.insert(
            dom.root_ref(),
            InstanceBuilder::new("Part").with_name("Tool"),
        );
        let roots = dom.root().children().to_vec();
        crate::model_file::write_dom(&mut dom, &roots, &dir.join("pack.rbxm")).unwrap();
        // A folder beside the pack is invisible to the engine.
        fs::write(dir.join("meta.yaml"), "ClassName: Folder\n").unwrap();

        let report = check_project(&root).expect("check runs");
        assert!(
            report
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "RV063"),
            "extra content is reported: {:?}",
            report.diagnostics
        );
        assert!(
            report
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code != "RV062"),
            "a readable pack is not an error"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unreadable_pack_is_an_error_not_a_silent_empty_instance() {
        let root = project(
            "broken-model",
            "root: src\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[],
        );
        let dir = root.join("src/Tool");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("pack.rbxm"), b"not a model").unwrap();

        let report = check_project(&root).expect("check runs");
        assert!(
            report
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "RV062"),
            "got: {:?}",
            report.diagnostics
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_clean_project_reports_nothing() {
        let root = project(
            "clean",
            "name: Clean\nroot: src\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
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
    fn unknown_keys_are_reported_with_the_canonical_suggestion() {
        let root = project(
            "shape",
            // `sync:` is not an alias of anything; a typo must be offered the
            // canonical `port`.
            "name: Shape\nroot: src\nsync: []\nporrt: 7683\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );
        let report = check_project(&root).expect("check runs");
        let unknown: Vec<&Diagnostic> = report
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "RV002")
            .collect();
        assert_eq!(unknown.len(), 2, "got: {:?}", report.diagnostics);
        let typo = unknown
            .iter()
            .find(|diagnostic| diagnostic.anchor.as_deref() == Some("porrt:"))
            .expect("the typo is reported");
        assert!(
            typo.message.contains("Did you mean 'port'?"),
            "got: {}",
            typo.message
        );
        assert!(unknown
            .iter()
            .any(|diagnostic| diagnostic.anchor.as_deref() == Some("sync:")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn nested_typos_are_reported_without_refusing_the_file() {
        let root = project(
            "nested-shape",
            "root: src\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n    depht: 1\n    models:\n      formatt: rbxmx\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );
        let report = check_project(&root).expect("the file still loads");
        let unknown: Vec<&Diagnostic> = report
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "RV002")
            .collect();
        assert_eq!(unknown.len(), 2, "got: {:?}", report.diagnostics);
        assert!(unknown.iter().any(|diagnostic| {
            diagnostic.anchor.as_deref() == Some("depht:")
                && diagnostic.message.contains("Did you mean 'depth'?")
        }));
        assert!(unknown.iter().any(|diagnostic| {
            diagnostic.anchor.as_deref() == Some("formatt:")
                && diagnostic.message.contains("Did you mean 'format'?")
        }));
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
        assert!(json.get("schemaVersion").is_none());
        let _ = fs::remove_dir_all(&root);
    }
}
