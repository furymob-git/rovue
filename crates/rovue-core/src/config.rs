use crate::{Result, RovueError};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Default burst-collapse window; see [`WatchConfig::debounce`].
pub const DEFAULT_DEBOUNCE_MS: u64 = 120;

pub const DEFAULT_PORT: u16 = 7683;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum SyncMode {
    #[default]
    Bidirectional,
    ToStudio,
    ToDisk,
    Manual,
}

impl std::str::FromStr for SyncMode {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_lowercase().replace(['-', '_'], "").as_str() {
            "bidirectional" | "bi" | "both" => Ok(SyncMode::Bidirectional),
            "tostudio" | "studio" => Ok(SyncMode::ToStudio),
            "todisk" | "disk" => Ok(SyncMode::ToDisk),
            "manual" => Ok(SyncMode::Manual),
            _ => Err(format!(
                "Unknown sync mode '{}'. Valid modes: bidirectional, toStudio, toDisk, manual",
                s
            )),
        }
    }
}

impl std::fmt::Display for SyncMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncMode::Bidirectional => write!(f, "bidirectional"),
            SyncMode::ToStudio => write!(f, "toStudio"),
            SyncMode::ToDisk => write!(f, "toDisk"),
            SyncMode::Manual => write!(f, "manual"),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum PriorityOption {
    Disk,
    Studio,
    #[default]
    Ask,
}

/// Who is allowed to write a subtree.
///
/// `disk` and `vendor` are the same thing for direction purposes (disk may
/// overwrite Studio, never the other way around); they differ in intent, which
/// the diagnostics report.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Ownership {
    #[default]
    Shared,
    Disk,
    Studio,
    Vendor,
}

impl std::str::FromStr for Ownership {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "shared" => Ok(Ownership::Shared),
            "disk" => Ok(Ownership::Disk),
            "studio" => Ok(Ownership::Studio),
            "vendor" => Ok(Ownership::Vendor),
            _ => Err(format!(
                "Unknown ownership '{}'. Valid values: shared, disk, studio, vendor",
                s
            )),
        }
    }
}

impl std::fmt::Display for Ownership {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ownership::Shared => write!(f, "shared"),
            Ownership::Disk => write!(f, "disk"),
            Ownership::Studio => write!(f, "studio"),
            Ownership::Vendor => write!(f, "vendor"),
        }
    }
}

/// How a model-backed instance is stored on disk.
///
/// The extension is the format: `.rbxm` is compact and opaque, `.rbxmx` is
/// text and reviewable in a diff.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ModelFormat {
    #[default]
    Rbxm,
    Rbxmx,
}

impl ModelFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ModelFormat::Rbxm => "rbxm",
            ModelFormat::Rbxmx => "rbxmx",
        }
    }
}

impl std::fmt::Display for ModelFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.extension())
    }
}

/// When Studio changes below a model-backed instance are written back.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum ModelWrite {
    /// Rewrite the model file as changes arrive (debounced by the watcher).
    #[default]
    Live,
    /// Only an explicit `rovue pull` (or `mode: toDisk`) writes the file.
    OnPull,
    /// The model is a read-only source for Studio.
    Never,
}

/// Model policy. This is what `models: true` resolves to.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelsConfig {
    #[serde(default, skip_serializing_if = "is_default_model_format")]
    pub format: ModelFormat,
    #[serde(default, skip_serializing_if = "is_default_model_write")]
    pub write: ModelWrite,
}

impl Default for ModelsConfig {
    fn default() -> Self {
        Self {
            format: ModelFormat::Rbxm,
            write: ModelWrite::Live,
        }
    }
}

/// The `models:` spelling: `false`, a format (`rbxm`/`rbxmx`), or the full block.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum ModelsSetting {
    Enabled(bool),
    Format(ModelFormat),
    Config(ModelsConfig),
}

impl ModelsSetting {
    /// `None` means model files are refused in this scope.
    pub fn resolved(&self) -> Option<ModelsConfig> {
        match self {
            ModelsSetting::Enabled(false) => None,
            ModelsSetting::Enabled(true) => Some(ModelsConfig::default()),
            ModelsSetting::Format(format) => Some(ModelsConfig {
                format: *format,
                ..ModelsConfig::default()
            }),
            ModelsSetting::Config(config) => Some(*config),
        }
    }
}

fn is_default_model_format(format: &ModelFormat) -> bool {
    *format == ModelFormat::default()
}

fn is_default_model_write(write: &ModelWrite) -> bool {
    *write == ModelWrite::default()
}

/// How many descendant levels a rule manages.
///
/// `0` is the instance alone: its own `meta.yaml`/`init.luau`, nothing below.
/// `All` is the default and means "the whole subtree".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Levels(u32),
    All,
}

impl Depth {
    pub fn limit(self) -> Option<u32> {
        match self {
            Depth::Levels(levels) => Some(levels),
            Depth::All => None,
        }
    }

    /// True when an instance `levels` below the rule root is managed.
    pub fn covers(self, levels: u32) -> bool {
        match self {
            Depth::Levels(limit) => levels <= limit,
            Depth::All => true,
        }
    }
}

impl Serialize for Depth {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Depth::Levels(levels) => serializer.serialize_u64(u64::from(*levels)),
            Depth::All => serializer.serialize_str("all"),
        }
    }
}

impl<'de> Deserialize<'de> for Depth {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct DepthVisitor;

        impl Visitor<'_> for DepthVisitor {
            type Value = Depth;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a descendant count such as 0 or 1, or `all`")
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<Depth, E> {
                u32::try_from(value)
                    .map(Depth::Levels)
                    .map_err(|_| E::custom("a depth is a non-negative integer"))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<Depth, E> {
                if value < 0 {
                    return Err(E::custom("a depth cannot be negative"));
                }
                self.visit_u64(value as u64)
            }

            fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Depth, E> {
                if value.trim().eq_ignore_ascii_case("all") {
                    Ok(Depth::All)
                } else {
                    value.trim().parse::<u32>().map(Depth::Levels).map_err(|_| {
                        E::custom(format!("'{value}' is not a depth (0, 1, ... or all)"))
                    })
                }
            }
        }

        deserializer.deserialize_any(DepthVisitor)
    }
}

/// Which way a write is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// A disk change is being sent to Studio.
    DiskToStudio,
    /// A Studio change is being written to disk.
    StudioToDisk,
}

/// A debounce duration written as `120ms`, `2s`, `1m`, or a bare number of
/// milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Millis(pub u64);

impl Default for Millis {
    fn default() -> Self {
        Millis(DEFAULT_DEBOUNCE_MS)
    }
}

impl Millis {
    pub fn as_duration(&self) -> Duration {
        Duration::from_millis(self.0)
    }
}

impl fmt::Display for Millis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}ms", self.0)
    }
}

impl Serialize for Millis {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

fn parse_millis(raw: &str) -> std::result::Result<u64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty duration".to_string());
    }
    let (digits, multiplier) = if let Some(value) = trimmed.strip_suffix("ms") {
        (value, 1_u64)
    } else if let Some(value) = trimmed.strip_suffix('s') {
        (value, 1_000)
    } else if let Some(value) = trimmed.strip_suffix('m') {
        (value, 60_000)
    } else {
        (trimmed, 1)
    };
    let value: u64 = digits
        .trim()
        .parse()
        .map_err(|_| format!("'{raw}' is not a duration like 120ms, 2s or 1m"))?;
    value
        .checked_mul(multiplier)
        .ok_or_else(|| format!("duration '{raw}' is too large"))
}

impl<'de> Deserialize<'de> for Millis {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct MillisVisitor;

        impl Visitor<'_> for MillisVisitor {
            type Value = Millis;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a duration such as 120ms, 2s, 1m, or a number of milliseconds")
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<Millis, E> {
                Ok(Millis(value))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<Millis, E> {
                u64::try_from(value)
                    .map(Millis)
                    .map_err(|_| E::custom("a debounce duration cannot be negative"))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Millis, E> {
                parse_millis(value).map(Millis).map_err(E::custom)
            }

            fn visit_string<E: de::Error>(self, value: String) -> std::result::Result<Millis, E> {
                self.visit_str(&value)
            }
        }

        deserializer.deserialize_any(MillisVisitor)
    }
}

/// An ignore declaration. Both spellings are accepted because both read well in
/// the file they belong to:
///
/// ```yaml
/// ignore: ["**/*.spec.luau"]   # patterns, usable on `tree:` entries
/// ignore: true                 # exclude everything this entry matches
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum IgnoreSpec {
    Disabled(bool),
    Patterns(Vec<String>),
}

impl<'de> Deserialize<'de> for IgnoreSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Disabled(bool),
            One(String),
            Many(Vec<String>),
        }

        Ok(match Raw::deserialize(deserializer)? {
            Raw::Disabled(value) => IgnoreSpec::Disabled(value),
            Raw::One(pattern) => IgnoreSpec::Patterns(vec![pattern]),
            Raw::Many(patterns) => IgnoreSpec::Patterns(patterns),
        })
    }
}

impl Default for IgnoreSpec {
    fn default() -> Self {
        IgnoreSpec::Disabled(false)
    }
}

impl IgnoreSpec {
    /// True when the entry opts out of matching entirely (`ignore: true`).
    pub fn is_excluded(&self) -> bool {
        matches!(self, IgnoreSpec::Disabled(true))
    }

    pub fn patterns(&self) -> &[String] {
        match self {
            IgnoreSpec::Patterns(patterns) => patterns,
            IgnoreSpec::Disabled(_) => &[],
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            IgnoreSpec::Disabled(value) => !value,
            IgnoreSpec::Patterns(patterns) => patterns.is_empty(),
        }
    }
}

/// Paths are written with `/` separators whatever the host OS.
///
/// A config authored on Windows with `src\Workspace` is unreadable on a
/// teammate's machine; the file is portable or it is wrong.
fn serialize_path<S: Serializer>(
    path: &Path,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_str(&path.display().to_string().replace('\\', "/"))
}

/// Normalizes a path for matching: `/` separators, no leading `./`, no
/// surrounding slashes.
pub fn normalize_config_path(value: &str) -> String {
    let normalized = value.trim().replace('\\', "/");
    let normalized = normalized.trim_matches('/');
    let normalized = normalized.strip_prefix("./").unwrap_or(normalized);
    normalized.trim_matches('/').to_string()
}

/// Normalizes a Roblox path to `Service/Child/...` form, dropping a leading
/// `game.` or `DataModel.`.
pub fn normalize_roblox_path(value: &str) -> String {
    let normalized = value.trim().replace(['\\', '.'], "/");
    let normalized = normalized.trim_matches('/');
    let stripped = normalized
        .strip_prefix("game/")
        .or_else(|| normalized.strip_prefix("DataModel/"))
        .unwrap_or(normalized);
    stripped.trim_matches('/').to_string()
}

/// One `tree:` entry: a disk directory mapped onto a Roblox subtree.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TreeRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Source directory. When omitted, the rule maps the project's `root`
    /// (default `src`) itself.
    #[serde(default, serialize_with = "serialize_path")]
    pub src: PathBuf,
    pub target: String,

    /// Direction override for this subtree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<SyncMode>,

    /// Who may write this subtree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ownership: Option<Ownership>,

    /// Patterns excluded inside this subtree.
    #[serde(default, skip_serializing_if = "IgnoreSpec::is_empty")]
    pub ignore: IgnoreSpec,

    /// How many descendant levels this rule manages. Omitted means all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<Depth>,

    /// Model storage inside this subtree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<ModelsSetting>,

    /// Conflict priority for this subtree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<PriorityOption>,
}

impl TreeRule {
    /// The common case: a source mapped onto a target, with every policy key
    /// left at its global default.
    pub fn mapped(src: impl Into<PathBuf>, target: impl Into<String>) -> Self {
        Self {
            name: None,
            src: src.into(),
            target: target.into(),
            mode: None,
            ownership: None,
            ignore: IgnoreSpec::default(),
            depth: None,
            models: None,
            priority: None,
        }
    }
}

/// One `rules:` entry: a path-level override applied after `tree:`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PathRule {
    #[serde(rename = "match")]
    pub pattern: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<SyncMode>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ownership: Option<Ownership>,

    #[serde(default, skip_serializing_if = "IgnoreSpec::is_empty")]
    pub ignore: IgnoreSpec,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<Depth>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<ModelsSetting>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<PriorityOption>,
}

/// Watcher tuning. Everything here is optional and defaults to today's
/// behavior.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WatchConfig {
    /// How long a burst of events on one path is collapsed before Rovue decides.
    #[serde(default, skip_serializing_if = "is_default_debounce")]
    pub debounce: Millis,

    /// Patterns that are invisible to Rovue: never watched, never mapped, never
    /// reported. Matched against the path relative to the project root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignore: Vec<String>,
}

impl WatchConfig {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// What Rovue does with a value that only restates Roblox's engine default.
///
/// The engine's own serialized default is the only oracle: the bundled
/// reflection table is third-party data, so a value is only dropped when a
/// capture taken from Studio proves it is a default. No capture means no
/// comparison and no removal, which is the safe direction.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DefaultsConfig {
    /// Remove default-valued properties when the editor saves a `meta.yaml`
    /// and when an explicit cleanup runs.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub strip: bool,

    /// Run the same pass at `serve` startup and around `push`/`pull`. Kept
    /// separate from `strip` so a project can keep editor cleanup while
    /// leaving long-running sync commands alone.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub on_sync: bool,
}

impl Default for DefaultsConfig {
    fn default() -> Self {
        Self {
            strip: true,
            on_sync: true,
        }
    }
}

impl DefaultsConfig {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RovueConfig {
    /// Optional project name. When it is absent the project is named after the
    /// directory holding `rovue.yaml`; see [`RovueConfig::project_name`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,

    #[serde(default = "default_version")]
    pub version: String,

    #[serde(default = "default_root", serialize_with = "serialize_path")]
    pub root: PathBuf,

    #[serde(default = "default_port", skip_serializing_if = "is_default_port")]
    pub port: u16,

    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub place_id: u64,

    #[serde(default, skip_serializing_if = "is_default_sync_mode")]
    pub mode: SyncMode,

    #[serde(default, skip_serializing_if = "is_default_priority")]
    pub priority: PriorityOption,

    /// Whether a rule container (`game.Workspace.Rovue`) is itself synced, as
    /// opposed to only its children. Sent to the plugin as `syncRoots`.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub sync_roots: bool,

    /// Whether the Studio reconciliation modal may open. `false` keeps every
    /// conflict resolution out of the modal (the CLI still reports it).
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub reconcile: bool,

    /// JSON Schema URL. Accepted so a generated header or a shared config never
    /// trips the unknown-key diagnostic; it has no runtime meaning.
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,

    /// Default descendant depth for every rule that does not override it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<Depth>,

    /// Default model policy for every rule that does not override it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<ModelsSetting>,

    #[serde(default, skip_serializing_if = "WatchConfig::is_default")]
    pub watch: WatchConfig,

    /// Default-value cleanup policy. Omitted from a written config when both
    /// switches keep their default (`true`, `true`).
    #[serde(default, skip_serializing_if = "DefaultsConfig::is_default")]
    pub defaults: DefaultsConfig,

    /// The sync tree.
    #[serde(
        default,
        deserialize_with = "deserialize_optional_one_or_many",
        skip_serializing_if = "Option::is_none"
    )]
    pub tree: Option<Vec<TreeRule>>,

    /// Per-path overrides, applied in order after the `tree:` entry matched.
    #[serde(
        default,
        deserialize_with = "deserialize_one_or_many_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub rules: Vec<PathRule>,
}

/// Accept both the list form and the single-entry form:
///
/// ```yaml
/// tree:
///   - src: src
///     target: game.Workspace.Rovue
/// tree:
///   src: src
///   target: game.Workspace.Rovue
/// ```
fn deserialize_optional_one_or_many<'de, D, T>(
    deserializer: D,
) -> std::result::Result<Option<Vec<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany<T> {
        One(T),
        Many(Vec<T>),
    }

    Ok(
        Option::<OneOrMany<T>>::deserialize(deserializer)?.map(|value| match value {
            OneOrMany::One(one) => vec![one],
            OneOrMany::Many(many) => many,
        }),
    )
}

fn deserialize_one_or_many_vec<'de, D, T>(deserializer: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(deserialize_optional_one_or_many(deserializer)?.unwrap_or_default())
}

/// Where a path sits with respect to the configured rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// No `tree:` rules at all: the project mirrors its whole watch directory.
    Mirror,
    /// A rule whose target is `game`/`DataModel`: everything is owned.
    WholeDataModel,
    /// Inside a rule target.
    Owned,
    /// Not covered by any rule.
    Unowned,
}

/// The policy that applies to one path, in whichever direction it is synced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyMatch {
    /// Normalized Roblox path (`Service/Child/...`), empty when unknown.
    pub roblox_path: String,
    /// Path relative to the project root, used for pattern matching.
    pub disk_relative: String,
    pub rule_index: Option<usize>,
    pub rule_name: Option<String>,
    pub rule_src: Option<PathBuf>,
    /// Normalized rule target.
    pub rule_target: Option<String>,
    pub scope: Scope,
    pub mode: SyncMode,
    pub ownership: Ownership,
    /// Resolved descendant limit for this path; `None` means the whole subtree.
    pub depth: Option<u32>,
    /// Resolved model policy; `None` means model files are refused here.
    pub models: Option<ModelsConfig>,
    pub priority: PriorityOption,
    /// True when the path sits below the rule's `depth` and is not managed.
    pub depth_exceeded: bool,
    /// The pattern that excluded this path, if any.
    pub ignored_by: Option<String>,
}

impl PolicyMatch {
    pub fn is_ignored(&self) -> bool {
        self.ignored_by.is_some()
    }

    /// True when the path *is* the rule container (`game.Workspace.Rovue`).
    pub fn is_rule_container(&self) -> bool {
        self.rule_target
            .as_deref()
            .is_some_and(|target| target == self.roblox_path)
    }

    /// True when the path lives under a rule target (the container itself does
    /// not count, because it is not an instance to write or delete).
    pub fn is_inside_rule(&self) -> bool {
        if self.depth_exceeded {
            return false;
        }
        matches!(self.scope, Scope::WholeDataModel)
            || match self.rule_target.as_deref() {
                Some(target) => self.roblox_path.starts_with(&format!("{target}/")),
                None => false,
            }
    }

    /// Whether a write in this direction is allowed by mode and ownership.
    ///
    /// An ignored path is never writable, in either direction.
    ///
    /// `manual` allows both directions: it means "only an explicit `push` or
    /// `pull` writes", and the automatic paths already refuse this mode before
    /// consulting the policy. Treating it as "neither direction" instead made
    /// `rovue pull` and `rovue push` report success while writing nothing.
    pub fn allows(&self, direction: Direction) -> bool {
        if self.is_ignored() {
            return false;
        }
        let mode_allows = match direction {
            Direction::DiskToStudio => matches!(
                self.mode,
                SyncMode::Bidirectional | SyncMode::ToStudio | SyncMode::Manual
            ),
            Direction::StudioToDisk => matches!(
                self.mode,
                SyncMode::Bidirectional | SyncMode::ToDisk | SyncMode::Manual
            ),
        };
        let ownership_allows = match direction {
            Direction::DiskToStudio => !matches!(self.ownership, Ownership::Studio),
            Direction::StudioToDisk => {
                matches!(self.ownership, Ownership::Shared | Ownership::Studio)
            }
        };
        mode_allows && ownership_allows
    }
}

fn default_true() -> bool {
    true
}

fn is_true(val: &bool) -> bool {
    *val
}

fn default_version() -> String {
    "0.0.0".to_string()
}

fn default_root() -> PathBuf {
    PathBuf::from("src")
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

fn is_default_port(port: &u16) -> bool {
    *port == DEFAULT_PORT
}

fn is_zero_u64(val: &u64) -> bool {
    *val == 0
}

fn is_default_sync_mode(mode: &SyncMode) -> bool {
    *mode == SyncMode::Bidirectional
}

fn is_default_priority(priority: &PriorityOption) -> bool {
    *priority == PriorityOption::Ask
}

fn is_default_debounce(debounce: &Millis) -> bool {
    *debounce == Millis::default()
}

/// A top-level key that `rovue fmt` separates from the previous section.
fn is_section_start(line: &str) -> bool {
    [
        "root:",
        "tree:",
        "rules:",
        "watch:",
        "defaults:",
        "models:",
        "depth:",
        "port:",
        "mode:",
        "priority:",
    ]
    .iter()
    .any(|key| line.starts_with(key))
}

/// The pre-v1 fallback: mirror every place service, derived from nothing in the
/// user's file.
///
/// Applied when a project has no `tree:` rules. This is a supported
/// configuration — "sync the whole DataModel" — so it is never reported as a
/// problem by `rovue check`; it is simply the set of rules the engine runs.
pub fn default_service_sync_rules(root: &Path) -> Vec<TreeRule> {
    let services = [
        "Workspace",
        "Lighting",
        "MaterialService",
        "ReplicatedFirst",
        "ReplicatedStorage",
        "ServerScriptService",
        "ServerStorage",
        "StarterGui",
        "StarterPack",
        "StarterPlayer",
        "Teams",
        "SoundService",
        "Players",
    ];

    services
        .iter()
        .map(|service| {
            let src_path = if root == Path::new(".") || root.as_os_str().is_empty() {
                PathBuf::from(service)
            } else {
                root.join(service)
            };
            TreeRule {
                name: Some(service.to_string()),
                ..TreeRule::mapped(src_path, service.to_string())
            }
        })
        .collect()
}

/// Values a `rules:` entry can override. `None` means "not declared here", so
/// the value inherited from `tree:` (or the project) survives.
#[derive(Debug, Default)]
struct RuleOverride {
    mode: Option<SyncMode>,
    ownership: Option<Ownership>,
    ignored_by: Option<String>,
    depth: Option<Depth>,
    depth_base: Option<String>,
    models: Option<ModelsSetting>,
    priority: Option<PriorityOption>,
}

/// The literal directory a glob starts with: `src/Weapon/**` -> `src/Weapon`.
/// `depth` on a path rule is counted from there, not from the project root.
fn glob_literal_prefix(pattern: &str) -> String {
    let pattern = pattern.strip_prefix('!').unwrap_or(pattern);
    let cut = pattern.find(['*', '?', '[', '{']).unwrap_or(pattern.len());
    normalize_config_path(&pattern[..cut])
}

fn path_levels(path: &str) -> u32 {
    u32::try_from(
        path.split('/')
            .filter(|segment| !segment.is_empty())
            .count(),
    )
    .unwrap_or(u32::MAX)
}

fn relative_levels(path: &str, base: &str) -> u32 {
    path_levels(path).saturating_sub(path_levels(base))
}

/// The level a disk path occupies in the rule's instance tree.
///
/// A file that describes the directory holding it — `init.luau`, `meta.yaml`,
/// `pack.rbxm` — *is* that directory's instance, so it sits one level above the
/// plain segment count. Counting segments made `src/init.luau` look like a
/// child of `src`, so a rule with `depth: 0` refused the very files that define
/// its own instance and `rovue check` reported them as outside every rule.
fn disk_levels(path: &str, base: &str) -> u32 {
    let levels = relative_levels(path, base);
    let name = path.rsplit('/').next().unwrap_or(path);
    let describes_its_directory = crate::script_files::init_script_kind(name).is_some()
        || name.eq_ignore_ascii_case("meta.yaml")
        || crate::model_file::is_packed_path(Path::new(name));
    if describes_its_directory {
        levels.saturating_sub(1)
    } else {
        levels
    }
}

impl RovueConfig {
    /// The name to show for this project.
    ///
    /// An explicit `name:` in `rovue.yaml` always wins. Without one the project
    /// is named after the directory that holds the config file, the way a git
    /// repository with no configured name falls back to its folder.
    /// `project_dir` should be the resolved (absolute) directory.
    pub fn project_name(&self, project_dir: &Path) -> String {
        if let Some(name) = self
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            return name.to_string();
        }

        project_dir
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != ".")
            .map(str::to_string)
            .unwrap_or_else(|| "RovueProject".to_string())
    }

    pub fn default_project(name: Option<&str>) -> Self {
        Self {
            name: name.map(str::to_string),
            version: "0.0.0".to_string(),
            root: PathBuf::from("src"),
            port: DEFAULT_PORT,
            place_id: 0,
            mode: SyncMode::Bidirectional,
            priority: PriorityOption::Ask,
            sync_roots: true,
            reconcile: true,
            schema: None,
            depth: None,
            models: None,
            watch: WatchConfig::default(),
            defaults: DefaultsConfig::default(),
            tree: None,
            rules: Vec::new(),
        }
    }

    pub fn minimal_project(name: Option<&str>) -> Self {
        Self {
            tree: Some(vec![TreeRule::mapped("src", "game.ReplicatedStorage")]),
            ..Self::default_project(name)
        }
    }

    /// Every place service, written out explicitly.
    ///
    /// This is the pre-1.0 implicit default made visible: a project created
    /// with `rovue init --template place` mirrors the whole place, and the file
    /// says so instead of leaving it to be discovered on the first pull.
    pub fn place_project(name: Option<&str>) -> Self {
        let project = Self::default_project(name);
        Self {
            tree: Some(default_service_sync_rules(&project.root)),
            ..project
        }
    }

    /// The rules that are actually in force, whether they were written under
    /// `tree:` or inherited from the pre-v1 per-service default.
    pub fn effective_tree_rules(&self) -> Vec<TreeRule> {
        match &self.tree {
            // `src` is optional: a rule that omits it maps the project root
            // itself. Resolving it here keeps every consumer (policy matching,
            // path mapping, diagnostics, workspace merge) on the same answer.
            Some(rules) => rules
                .iter()
                .cloned()
                .map(|mut rule| {
                    if rule.src.as_os_str().is_empty() {
                        rule.src = self.root.clone();
                    }
                    rule
                })
                .collect(),
            None => default_service_sync_rules(&self.root),
        }
    }

    /// True when the file declares its own rules rather than relying on the
    /// pre-v1 default.
    pub fn has_explicit_tree(&self) -> bool {
        self.tree.is_some()
    }

    /// `watch.ignore` is terminal: the first stage of every lookup. Negation is
    /// honored, so a later `!pattern` can bring a path back.
    fn watch_ignore_pattern(&self, disk_relative: &str) -> Option<String> {
        if !crate::glob::matches_with_negation(&self.watch.ignore, disk_relative) {
            return None;
        }
        self.watch
            .ignore
            .iter()
            .rev()
            .find(|pattern| crate::glob::glob_match(pattern, disk_relative))
            .cloned()
    }

    /// Apply `rules:` in order on top of the selected `tree:` entry.
    ///
    /// Returns the last value declared for each key: a rule that omits a key
    /// leaves the inherited value alone, which is what lets a narrow rule tweak
    /// only `ownership`.
    fn rule_override(&self, disk_relative: &str) -> RuleOverride {
        let mut over = RuleOverride::default();

        // Last match wins, so a later rule can re-enable a path an earlier one
        // excluded.
        for rule in &self.rules {
            if !crate::glob::glob_match(&rule.pattern, disk_relative)
                && !disk_relative.starts_with(&format!("{}/", normalize_config_path(&rule.pattern)))
            {
                continue;
            }
            if rule.ignore.is_excluded() {
                over.ignored_by = Some(rule.pattern.clone());
                over.mode = None;
                over.ownership = None;
                continue;
            }
            over.ignored_by = None;
            if !rule.ignore.patterns().is_empty()
                && crate::glob::matches_with_negation(rule.ignore.patterns(), disk_relative)
            {
                over.ignored_by = Some(rule.pattern.clone());
            }
            if let Some(value) = rule.mode {
                over.mode = Some(value);
            }
            if let Some(value) = rule.ownership {
                over.ownership = Some(value);
            }
            if let Some(value) = rule.depth {
                over.depth = Some(value);
                over.depth_base = Some(glob_literal_prefix(&rule.pattern));
            }
            if let Some(value) = &rule.models {
                over.models = Some(value.clone());
            }
            if let Some(value) = rule.priority {
                over.priority = Some(value);
            }
        }

        over
    }

    fn apply_rule_policy(&self, mut policy: PolicyMatch, rule: Option<&TreeRule>) -> PolicyMatch {
        // A rule that does not declare `depth`/`models`/`priority` inherits the
        // project-wide value, so a config only states what it means to change.
        let mut depth = self.depth;
        let mut depth_base = rule
            .map(|rule| normalize_config_path(&rule.src.display().to_string()))
            .unwrap_or_default();
        let mut depth_base_roblox = rule
            .map(|rule| normalize_roblox_path(&rule.target))
            .unwrap_or_default();
        let mut models = Some(self.models.clone().unwrap_or(ModelsSetting::Enabled(true)));
        let mut priority = self.priority;

        if let Some(tree_rule) = rule {
            if tree_rule.ignore.is_excluded() {
                policy.ignored_by = Some(format!(
                    "tree:{}/**",
                    normalize_config_path(&tree_rule.src.display().to_string())
                ));
            } else if !tree_rule.ignore.patterns().is_empty()
                && crate::glob::matches_with_negation(
                    tree_rule.ignore.patterns(),
                    &policy.disk_relative,
                )
            {
                policy.ignored_by = policy
                    .ignored_by
                    .take()
                    .or_else(|| Some(tree_rule.ignore.patterns()[0].clone()));
            }
            if let Some(mode) = tree_rule.mode {
                policy.mode = mode;
            }
            if let Some(ownership) = tree_rule.ownership {
                policy.ownership = ownership;
            }
            if let Some(value) = tree_rule.depth {
                depth = Some(value);
                depth_base = normalize_config_path(&tree_rule.src.display().to_string());
                depth_base_roblox = normalize_roblox_path(&tree_rule.target);
            }
            if let Some(value) = &tree_rule.models {
                models = Some(value.clone());
            }
            if let Some(value) = tree_rule.priority {
                priority = value;
            }
        }

        let over = self.rule_override(&policy.disk_relative);
        if let Some(ignored_by) = over.ignored_by {
            policy.ignored_by = Some(ignored_by);
        }
        if let Some(mode) = over.mode {
            policy.mode = mode;
        }
        if let Some(ownership) = over.ownership {
            policy.ownership = ownership;
        }
        if let Some(value) = over.depth {
            depth = Some(value);
            depth_base = over.depth_base.unwrap_or_default();
        }
        if let Some(value) = over.models {
            models = Some(value);
        }
        if let Some(value) = over.priority {
            priority = value;
        }
        if let Some(ignored_by) = self.watch_ignore_pattern(&policy.disk_relative) {
            policy.ignored_by = Some(ignored_by);
        }

        policy.depth = depth.and_then(Depth::limit);
        policy.models = models.as_ref().and_then(ModelsSetting::resolved);
        policy.priority = priority;

        // `depth: 0` on `src/Weapon` manages `src/Weapon` itself and refuses
        // everything below it. Those paths stay unowned, so no write path can
        // create, delete or report them.
        if let Some(limit) = policy.depth {
            // Disk paths are counted from the rule source; Studio paths have no
            // disk name of their own and are counted from the rule target.
            let levels = if !policy.disk_relative.is_empty() {
                Some(disk_levels(&policy.disk_relative, &depth_base))
            } else if !policy.roblox_path.is_empty() {
                Some(relative_levels(&policy.roblox_path, &depth_base_roblox))
            } else {
                None
            };
            if levels.is_some_and(|levels| levels > limit) {
                policy.depth_exceeded = true;
                policy.scope = Scope::Unowned;
            }
        }

        policy
    }

    /// Resolve the policy for a path relative to the project root.
    pub fn policy_for_disk_path(&self, disk_relative: &str) -> PolicyMatch {
        let disk_relative = normalize_config_path(disk_relative);
        let rules = self.effective_tree_rules();

        let mut best: Option<(usize, usize)> = None;
        for (index, rule) in rules.iter().enumerate() {
            let src = normalize_config_path(&rule.src.display().to_string());
            let matches = if src.is_empty() || src == "." {
                true
            } else {
                disk_relative == src
                    || disk_relative.starts_with(&format!("{src}/"))
                    || crate::glob::glob_match(&format!("{src}/**"), &disk_relative)
                    || crate::glob::glob_match(&src, &disk_relative)
            };
            if !matches {
                continue;
            }
            if best.is_none_or(|(_, length)| src.len() > length) {
                best = Some((index, src.len()));
            }
        }

        let mut policy = PolicyMatch {
            roblox_path: String::new(),
            disk_relative: disk_relative.clone(),
            rule_index: None,
            rule_name: None,
            rule_src: None,
            rule_target: None,
            scope: if rules.is_empty() {
                Scope::Mirror
            } else {
                Scope::Unowned
            },
            mode: self.mode,
            ownership: Ownership::Shared,
            depth: self.depth.and_then(Depth::limit),
            models: Some(
                self.models
                    .as_ref()
                    .and_then(ModelsSetting::resolved)
                    .unwrap_or_default(),
            ),
            priority: self.priority,
            depth_exceeded: false,
            ignored_by: None,
        };

        let matched_rule = best.map(|(index, _)| index);
        if let Some(index) = matched_rule {
            let rule = &rules[index];
            let target = normalize_roblox_path(&rule.target);
            let src = normalize_config_path(&rule.src.display().to_string());
            let suffix = if src.is_empty() || src == "." {
                disk_relative.clone()
            } else {
                disk_relative
                    .strip_prefix(&src)
                    .unwrap_or("")
                    .trim_matches('/')
                    .to_string()
            };
            policy.rule_index = Some(index);
            policy.rule_name = rule.name.clone();
            policy.rule_src = Some(rule.src.clone());
            policy.scope = if target.is_empty() || target == "game" || target == "DataModel" {
                Scope::WholeDataModel
            } else {
                Scope::Owned
            };
            policy.roblox_path = if suffix.is_empty() {
                target.clone()
            } else if target.is_empty() {
                suffix
            } else {
                format!("{target}/{suffix}")
            };
            policy.rule_target = Some(target);
        }

        self.apply_rule_policy(policy, matched_rule.map(|index| &rules[index]))
    }

    /// Resolve the policy for a Roblox path such as `game.Workspace.Rovue.UI`.
    pub fn policy_for_roblox_path(&self, roblox_path: &str) -> PolicyMatch {
        let normalized = normalize_roblox_path(roblox_path);
        let rules = self.effective_tree_rules();

        let mut best: Option<(usize, usize)> = None;
        for (index, rule) in rules.iter().enumerate() {
            let target = normalize_roblox_path(&rule.target);
            let matches = if target.is_empty() || target == "game" || target == "DataModel" {
                true
            } else {
                normalized == target || normalized.starts_with(&format!("{target}/"))
            };
            if !matches {
                continue;
            }
            if best.is_none_or(|(_, length)| target.len() > length) {
                best = Some((index, target.len()));
            }
        }

        let mut policy = PolicyMatch {
            roblox_path: normalized.clone(),
            disk_relative: String::new(),
            rule_index: None,
            rule_name: None,
            rule_src: None,
            rule_target: None,
            scope: if rules.is_empty() {
                Scope::Mirror
            } else {
                Scope::Unowned
            },
            mode: self.mode,
            ownership: Ownership::Shared,
            depth: self.depth.and_then(Depth::limit),
            models: Some(
                self.models
                    .as_ref()
                    .and_then(ModelsSetting::resolved)
                    .unwrap_or_default(),
            ),
            priority: self.priority,
            depth_exceeded: false,
            ignored_by: None,
        };

        let matched_rule = best.map(|(index, _)| index);
        if let Some(index) = matched_rule {
            let rule = &rules[index];
            let target = normalize_roblox_path(&rule.target);
            let src = normalize_config_path(&rule.src.display().to_string());
            let suffix = if target.is_empty() || target == "game" || target == "DataModel" {
                normalized.clone()
            } else {
                normalized
                    .strip_prefix(&target)
                    .unwrap_or("")
                    .trim_matches('/')
                    .to_string()
            };
            policy.disk_relative = if src.is_empty() || src == "." {
                suffix.clone()
            } else if suffix.is_empty() {
                src.clone()
            } else {
                format!("{src}/{suffix}")
            };
            policy.rule_index = Some(index);
            policy.rule_name = rule.name.clone();
            policy.rule_src = Some(rule.src.clone());
            policy.scope = if target.is_empty() || target == "game" || target == "DataModel" {
                Scope::WholeDataModel
            } else {
                Scope::Owned
            };
            policy.rule_target = Some(target);
        }

        self.apply_rule_policy(policy, matched_rule.map(|index| &rules[index]))
    }

    pub fn load_from_dir(dir: &Path) -> Result<Self> {
        let yaml_path = dir.join("rovue.yaml");
        if yaml_path.exists() {
            let content = fs::read_to_string(&yaml_path)?;
            let config: RovueConfig = serde_yaml::from_str(&content)?;
            return Ok(config);
        }

        let json_path = dir.join("rovue.json");
        if json_path.exists() {
            let content = fs::read_to_string(&json_path)?;
            let config: RovueConfig = serde_json::from_str(&content)?;
            return Ok(config);
        }

        Err(RovueError::ConfigNotFound(dir.display().to_string()))
    }

    /// The config as `rovue fmt` and `rovue init` write it: a blank line before
    /// each section, and sequences indented under their key the way every
    /// hand-written example is.
    pub fn to_yaml_string(&self) -> Result<String> {
        let content = serde_yaml::to_string(self)?;
        let mut formatted: Vec<String> = Vec::new();
        let mut in_sequence = false;

        for (i, line) in content.lines().enumerate() {
            if line.trim().is_empty() {
                in_sequence = false;
            } else if !line.starts_with(' ') {
                // serde_yaml writes a top-level sequence at column 0; indent the
                // whole block so the file reads like its own documentation.
                in_sequence = line.starts_with("- ") || line == "-";
            }

            let rendered = if in_sequence {
                format!("  {line}")
            } else {
                line.to_string()
            };
            if i > 0
                && !in_sequence
                && is_section_start(&rendered)
                && !formatted.last().is_none_or(|previous| previous.is_empty())
            {
                formatted.push(String::new());
            }
            formatted.push(rendered);
        }

        let mut result = formatted.join("\n");
        result.push('\n');
        Ok(result)
    }

    pub fn save_to_dir(&self, dir: &Path) -> Result<()> {
        let config_path = dir.join("rovue.yaml");
        let content = self.to_yaml_string()?;
        fs::write(config_path, content)?;
        Ok(())
    }
}

/// Directories a workspace search never descends into: generated output and
/// version-control metadata never hold a project worth serving.
const WORKSPACE_SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "build",
    "Library",
];

/// One project found under a workspace root.
#[derive(Debug, Clone)]
pub struct WorkspaceProject {
    pub dir: PathBuf,
    pub config: RovueConfig,
}

/// Several projects served by one server.
///
/// `config` is the merged view: every project's `tree` sources have been
/// rewritten relative to `root`, so one watcher and one Studio connection cover
/// them all. `primary_dir` is the project whose global settings (mode, priority,
/// port) won, when the root itself holds a `rovue.yaml`.
#[derive(Debug, Clone)]
pub struct Workspace {
    pub root: PathBuf,
    pub config: RovueConfig,
    pub projects: Vec<WorkspaceProject>,
    pub primary_dir: Option<PathBuf>,
}

impl Workspace {
    /// True when more than one project was found and their rules were merged.
    pub fn is_merged(&self) -> bool {
        self.projects.len() > 1
    }

    /// `(project directory relative to the workspace root, project config)` in
    /// discovery order, for the serve summary.
    pub fn summaries(&self) -> Vec<(String, RovueConfig)> {
        self.projects
            .iter()
            .map(|project| {
                let relative = project.dir.strip_prefix(&self.root).unwrap_or(&project.dir);
                let label = normalize_config_path(&relative.display().to_string());
                (label, project.config.clone())
            })
            .collect()
    }
}

/// Every directory at or below `root` that holds a `rovue.yaml` (or
/// `rovue.json`), nearest first.
///
/// Generated directories (`target`, `build`, `node_modules`, `Library`) and
/// hidden directories are not searched: they are outputs, not projects.
pub fn discover_projects(root: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 || !entry.file_type().is_dir() {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            !name.starts_with('.') && !WORKSPACE_SKIP_DIRS.contains(&name.as_ref())
        })
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.file_type().is_dir())
        .map(walkdir::DirEntry::into_path)
        .filter(|dir| dir.join("rovue.yaml").is_file() || dir.join("rovue.json").is_file())
        .collect();

    found.sort();
    found
}

/// Load every project under `root` and merge their rules into one config.
///
/// The root's own `rovue.yaml`, when present, provides the global settings;
/// otherwise the defaults are used and only the discovered projects contribute
/// rules. Nested projects keep their direction as a per-rule override, so a
/// project declared `mode: toStudio` stays one-way inside a bidirectional
/// workspace.
pub fn load_workspace(root: &Path) -> Result<Workspace> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let dirs = discover_projects(&root);

    let mut projects = Vec::with_capacity(dirs.len());
    for dir in dirs {
        let config = RovueConfig::load_from_dir(&dir).map_err(|error| {
            RovueError::Generic(format!("{}: {error}", dir.join("rovue.yaml").display()))
        })?;
        projects.push(WorkspaceProject { dir, config });
    }

    let primary_dir = projects
        .iter()
        .find(|project| project.dir == root)
        .map(|project| project.dir.clone());
    let primary = primary_dir
        .as_ref()
        .and_then(|dir| projects.iter().find(|project| &project.dir == dir))
        .map(|project| &project.config);

    let config = merge_projects(&root, &projects, primary)?;
    Ok(Workspace {
        root,
        config,
        projects,
        primary_dir,
    })
}

/// The merged config only, for reloading after a `rovue.yaml` edit.
///
/// Deleting the last project is refused: the server keeps its previous rules
/// instead of quietly syncing nothing.
pub fn load_workspace_config(root: &Path) -> Result<RovueConfig> {
    let workspace = load_workspace(root)?;
    if workspace.projects.is_empty() {
        return Err(RovueError::Generic(format!(
            "no rovue.yaml left under {}; keeping the previous configuration",
            root.display()
        )));
    }
    Ok(workspace.config)
}

fn merge_projects(
    root: &Path,
    projects: &[WorkspaceProject],
    primary: Option<&RovueConfig>,
) -> Result<RovueConfig> {
    let mut merged = primary.cloned().unwrap_or_else(|| {
        let name = root.file_name().and_then(|name| name.to_str());
        RovueConfig::default_project(name)
    });
    merged.root = PathBuf::from(".");
    merged.tree = Some(Vec::new());
    merged.rules = Vec::new();
    merged.watch.ignore = Vec::new();

    // An implicit tree maps every service from `root`; two of those cannot
    // coexist, and merging one with explicit rules silently produced an
    // ambiguous mapping instead of an error.
    if projects.len() > 1 {
        if let Some(project) = projects
            .iter()
            .find(|project| project.config.tree.is_none())
        {
            return Err(RovueError::Generic(format!(
                "{} declares no `tree:` rules. When several rovue.yaml files are served together, \
                 every project needs explicit tree rules so Rovue knows which disk folder maps to \
                 which Roblox subtree.",
                project.dir.join("rovue.yaml").display()
            )));
        }
    }

    // target -> (source, project) already claimed, used to refuse two projects
    // writing the same or a nested Roblox subtree from different folders.
    let mut claimed: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    let mut merged_rules: Vec<TreeRule> = Vec::new();
    let mut path_rules: Vec<PathRule> = Vec::new();
    let mut ignores: Vec<String> = Vec::new();
    let mut debounce = merged.watch.debounce;

    for project in projects {
        let relative_dir = project
            .dir
            .strip_prefix(root)
            .map(|dir| normalize_config_path(&dir.display().to_string()))
            .unwrap_or_default();

        for mut rule in project.config.effective_tree_rules() {
            let source = normalize_lexically(&if rule.src.is_absolute() {
                rule.src.clone()
            } else {
                project.dir.join(&rule.src)
            });
            let source = source.strip_prefix(root).map_err(|_| {
                RovueError::Generic(format!(
                    "{}: tree source '{}' is outside the served root {}.",
                    project.dir.join("rovue.yaml").display(),
                    rule.src.display(),
                    root.display()
                ))
            })?;
            let source = normalize_config_path(&source.display().to_string());
            let source = if source.is_empty() {
                PathBuf::from(".")
            } else {
                PathBuf::from(source)
            };
            rule.src = source.clone();

            // A nested project's global direction applies to its own subtree;
            // an explicit per-rule mode keeps precedence.
            if rule.mode.is_none() && project.config.mode != merged.mode {
                rule.mode = Some(project.config.mode);
            }
            if rule.depth.is_none() {
                rule.depth = project.config.depth;
            }
            if rule.models.is_none() {
                rule.models = project.config.models.clone();
            }
            if rule.priority.is_none() && project.config.priority != merged.priority {
                rule.priority = Some(project.config.priority);
            }

            let target = normalize_roblox_path(&rule.target).to_lowercase();
            let conflict = claimed
                .iter()
                .find(|(claimed_target, _, _)| targets_overlap(&target, claimed_target));
            if let Some((claimed_target, claimed_source, claimed_dir)) = conflict {
                if claimed_target == &target && claimed_source == &source {
                    // The same mapping declared twice is harmless.
                    continue;
                }
                return Err(RovueError::Generic(format!(
                    "{}: tree target '{}' (from '{}') overlaps '{}' already mapped from '{}' by {}. \
                     Each project served together needs its own Roblox subtree.",
                    project.dir.join("rovue.yaml").display(),
                    rule.target,
                    rule.src.display(),
                    claimed_target,
                    claimed_source.display(),
                    claimed_dir.join("rovue.yaml").display()
                )));
            }

            claimed.push((target, source, project.dir.clone()));
            merged_rules.push(rule);
        }

        for rule in &project.config.rules {
            let mut rule = rule.clone();
            rule.pattern = prefix_glob(&relative_dir, &rule.pattern);
            path_rules.push(rule);
        }
        for pattern in &project.config.watch.ignore {
            ignores.push(prefix_glob(&relative_dir, pattern));
        }
        debounce = Millis(debounce.0.max(project.config.watch.debounce.0));
    }

    // Studio paths are matched in order, so the most specific subtree has to
    // come first: `Workspace/Tests` must win over `Workspace`.
    merged_rules.sort_by_key(|rule| {
        std::cmp::Reverse(
            normalize_roblox_path(&rule.target)
                .split('/')
                .filter(|segment| !segment.is_empty())
                .count(),
        )
    });

    merged.tree = Some(merged_rules);
    merged.rules = path_rules;
    merged.watch.ignore = ignores;
    merged.watch.debounce = debounce;
    Ok(merged)
}

/// Lexical `.`/`..` normalization: the source may not exist yet, so
/// `canonicalize` cannot be used.
fn normalize_lexically(path: &Path) -> PathBuf {
    let mut components: Vec<std::path::Component> = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if matches!(components.last(), Some(std::path::Component::Normal(_))) {
                    components.pop();
                }
            }
            other => components.push(other),
        }
    }
    let mut normalized = PathBuf::new();
    for component in components {
        normalized.push(component.as_os_str());
    }
    normalized
}

/// A workspace prefix for a project-relative glob (`src/**` -> `app/src/**`).
fn prefix_glob(relative_dir: &str, pattern: &str) -> String {
    if relative_dir.is_empty() {
        return pattern.to_string();
    }
    let (negated, body) = match pattern.strip_prefix('!') {
        Some(body) => (true, body),
        None => (false, pattern),
    };
    let body = body.trim_start_matches("./").trim_matches('/');
    let combined = if body.is_empty() {
        relative_dir.to_string()
    } else {
        format!("{relative_dir}/{body}")
    };
    if negated {
        format!("!{combined}")
    } else {
        combined
    }
}

/// Two Roblox targets conflict when one is the other or contains it: both
/// projects would write the same instances from different folders.
fn targets_overlap(left: &str, right: &str) -> bool {
    left.is_empty()
        || right.is_empty()
        || left == right
        || left
            .strip_prefix(right)
            .is_some_and(|rest| rest.starts_with('/'))
        || right
            .strip_prefix(left)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write_project(root: &Path, dir: &str, yaml: &str) {
        let project = root.join(dir);
        fs::create_dir_all(project.join("src")).expect("create project");
        fs::write(project.join("rovue.yaml"), yaml).expect("write config");
    }

    fn config_with(tree: Vec<TreeRule>) -> RovueConfig {
        RovueConfig {
            tree: Some(tree),
            ..RovueConfig::default_project(None)
        }
    }

    fn rule(src: &str, target: &str) -> TreeRule {
        TreeRule::mapped(src, target)
    }

    #[test]
    fn workspace_merges_descendant_projects_relative_to_its_root() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write_project(
            root,
            "game",
            "tree:\n  - src: src\n    target: game.Workspace.Folder\n",
        );
        write_project(
            root,
            "tests",
            "mode: toStudio\ntree:\n  - src: src\n    target: game.Workspace.Tests\n",
        );

        let workspace = load_workspace(root).expect("workspace loads");
        assert!(workspace.is_merged());

        let rules = workspace.config.effective_tree_rules();
        assert_eq!(rules.len(), 2, "one rule per project: {rules:?}");
        assert!(rules.iter().any(|rule| {
            rule.src == std::path::Path::new("game/src") && rule.target == "game.Workspace.Folder"
        }));
        let tests = rules
            .iter()
            .find(|rule| rule.target == "game.Workspace.Tests")
            .expect("tests rule");
        assert_eq!(tests.src, PathBuf::from("tests/src"));
        assert_eq!(
            tests.mode,
            Some(SyncMode::ToStudio),
            "a nested project keeps its direction"
        );
    }

    #[test]
    fn merged_sources_map_to_their_own_roblox_targets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write_project(
            root,
            "game",
            "tree:\n  - src: src\n    target: game.Workspace.Folder\n",
        );
        write_project(
            root,
            "tests",
            "mode: toStudio\ntree:\n  - src: src\n    target: game.Workspace.Tests\n",
        );

        let workspace = load_workspace(root).expect("workspace loads");
        let map = |relative: &str| {
            crate::sync::SyncEngine::try_map_path_to_roblox(
                &root.join(relative),
                root,
                &workspace.config,
            )
        };

        assert_eq!(
            map("game/src/Parts"),
            Some("game/Workspace/Folder/Parts".to_string()),
            "the game project maps below its own target"
        );
        assert_eq!(
            map("tests/src/Specs"),
            Some("game/Workspace/Tests/Specs".to_string()),
            "the tests project does not land under the game target"
        );
    }

    #[test]
    fn workspace_orders_specific_targets_before_their_parents() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write_project(
            root,
            "a",
            "tree:\n  - src: src\n    target: game.Workspace.Tests\n",
        );
        write_project(
            root,
            "b",
            "tree:\n  - src: src\n    target: game.Workspace.Folder.Deep\n",
        );

        let workspace = load_workspace(root).expect("workspace loads");
        let first = &workspace.config.effective_tree_rules()[0];
        assert_eq!(
            first.target, "game.Workspace.Folder.Deep",
            "the deepest target must be matched first"
        );
    }

    #[test]
    fn workspace_refuses_overlapping_or_implicit_rules() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write_project(
            root,
            "game",
            "tree:\n  - src: src\n    target: game.Workspace.Folder\n",
        );
        write_project(
            root,
            "other",
            "tree:\n  - src: src\n    target: game.Workspace\n",
        );
        let error = load_workspace(root).expect_err("overlap is refused");
        assert!(
            error.to_string().contains("overlaps"),
            "unexpected error: {error}"
        );

        write_project(root, "other", "root: src\n");
        let error = load_workspace(root).expect_err("implicit tree is refused");
        assert!(
            error.to_string().contains("declares no `tree:`"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn workspace_skips_generated_directories_and_prefixes_path_rules() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write_project(
            root,
            "game",
            "tree:\n  - src: src\n    target: game.Workspace.Folder\nrules:\n  - match: src/vendor/**\n    mode: toDisk\n",
        );
        write_project(
            root,
            "target/generated",
            "tree:\n  - src: src\n    target: game.Workspace.Generated\n",
        );

        let workspace = load_workspace(root).expect("workspace loads");
        assert_eq!(workspace.projects.len(), 1, "target/ is not searched");
        assert_eq!(
            workspace.config.rules[0].pattern, "game/src/vendor/**",
            "path rules follow the project prefix"
        );
        assert_eq!(workspace.config.rules[0].mode, Some(SyncMode::ToDisk));
    }

    #[test]
    fn only_the_canonical_tree_and_mode_spellings_parse() {
        let modern: RovueConfig = serde_yaml::from_str(
            "name: Modern\ntree:\n  - src: src\n    target: game.Workspace.Rovue\nmode: toDisk\n",
        )
        .expect("modern config parses");
        assert_eq!(modern.tree.as_ref().map(Vec::len), Some(1));
        assert_eq!(modern.mode, SyncMode::ToDisk);

        // The pre-v1 spellings are not config, and Rovue never shipped: they
        // are ignored as unknown keys just like any other typo.
        let legacy: RovueConfig = serde_yaml::from_str(
            "name: Legacy\nsync:\n  - src: src\n    target: game.Workspace.Rovue\nsync_mode: toDisk\n",
        )
        .expect("unknown keys are ignored so `rovue check` can report them");
        assert!(legacy.tree.is_none(), "`sync:` must not map onto `tree:`");
        assert_eq!(legacy.mode, SyncMode::Bidirectional);

        let yaml = modern.to_yaml_string().unwrap();
        assert!(yaml.contains("tree:"), "got:\n{yaml}");
        assert!(yaml.contains("mode: toDisk"), "got:\n{yaml}");
    }

    #[test]
    fn a_written_config_carries_no_bookkeeping_key() {
        for config in [
            RovueConfig::default_project(Some("Default")),
            RovueConfig::minimal_project(Some("Minimal")),
            RovueConfig::place_project(Some("Place")),
        ] {
            let yaml = config.to_yaml_string().unwrap();
            assert!(
                !yaml.contains("schemaVersion"),
                "every template writes a clean file, got\n{yaml}"
            );
        }
    }

    #[test]
    fn defaults_cleanup_is_on_by_default_and_written_only_when_changed() {
        let config: RovueConfig = serde_yaml::from_str("root: src\n").expect("parses");
        assert!(config.defaults.strip);
        assert!(config.defaults.on_sync);
        assert!(
            !config.to_yaml_string().unwrap().contains("defaults:"),
            "a config that agrees with the default must not spell it out"
        );

        let custom: RovueConfig =
            serde_yaml::from_str("defaults:\n  strip: false\n  onSync: false\n")
                .expect("defaults parses");
        assert!(!custom.defaults.strip);
        assert!(!custom.defaults.on_sync);
        let written = custom.to_yaml_string().unwrap();
        assert!(written.contains("defaults:"), "got:\n{written}");
        assert!(written.contains("strip: false"), "got:\n{written}");
        assert!(written.contains("onSync: false"), "got:\n{written}");

        // Permissive: a typo in a nested block no longer rejects the file.
        // `rovue check` reports it as RV002 while the rest of the config loads.
        let unknown = serde_yaml::from_str::<RovueConfig>("defaults:\n  strp: false\n")
            .expect("unknown nested keys are accepted so `check` can point at them");
        assert!(unknown.defaults.strip);
    }

    #[test]
    fn watch_defaults_and_duration_parsing() {
        let config: RovueConfig = serde_yaml::from_str("root: src\n").expect("parses");
        assert_eq!(config.watch.debounce, Millis(120));
        assert!(config.watch.ignore.is_empty());
        // Defaults are not written out.
        let yaml = config.to_yaml_string().unwrap();
        assert!(!yaml.contains("watch:"), "got:\n{yaml}");

        let custom: RovueConfig =
            serde_yaml::from_str("watch:\n  debounce: 2s\n  ignore: [\"**/*.tmp\"]\n")
                .expect("watch parses");
        assert_eq!(custom.watch.debounce, Millis(2_000));
        assert_eq!(custom.watch.ignore, vec!["**/*.tmp".to_string()]);
        assert!(custom
            .to_yaml_string()
            .unwrap()
            .contains("debounce: 2000ms"));
    }

    #[test]
    fn ignore_spec_accepts_patterns_and_the_exclude_form() {
        let patterns: IgnoreSpec = serde_yaml::from_str("[\"**/*.bak\"]").expect("list");
        assert_eq!(patterns.patterns(), ["**/*.bak".to_string()]);
        assert!(!patterns.is_excluded());

        let excluded: IgnoreSpec = serde_yaml::from_str("true").expect("bool");
        assert!(excluded.is_excluded());
    }

    #[test]
    fn policy_defaults_allow_both_directions() {
        let config = config_with(vec![rule("src", "game.Workspace.Rovue")]);
        let policy = config.policy_for_roblox_path("game.Workspace.Rovue.UI.Button");
        assert_eq!(policy.scope, Scope::Owned);
        assert_eq!(policy.disk_relative, "src/UI/Button");
        assert!(policy.allows(Direction::DiskToStudio));
        assert!(policy.allows(Direction::StudioToDisk));

        let container = config.policy_for_roblox_path("game.Workspace.Rovue");
        assert!(container.is_rule_container());
        assert!(!container.is_inside_rule());
    }

    #[test]
    fn ownership_and_mode_gate_the_right_direction() {
        let mut studio_owned = config_with(vec![rule("src/ui", "game.StarterGui.App")]);
        studio_owned.tree.as_mut().unwrap()[0].ownership = Some(Ownership::Studio);
        let policy = studio_owned.policy_for_roblox_path("game.StarterGui.App.Main");
        assert!(policy.allows(Direction::StudioToDisk));
        assert!(!policy.allows(Direction::DiskToStudio));

        let mut disk_owned = config_with(vec![rule("gen", "game.ReplicatedStorage.Api")]);
        disk_owned.tree.as_mut().unwrap()[0].ownership = Some(Ownership::Disk);
        let policy = disk_owned.policy_for_roblox_path("game.ReplicatedStorage.Api.Client");
        assert!(policy.allows(Direction::DiskToStudio));
        assert!(!policy.allows(Direction::StudioToDisk));

        let mut push_only = config_with(vec![rule("gen", "game.ReplicatedStorage.Api")]);
        push_only.tree.as_mut().unwrap()[0].mode = Some(SyncMode::ToStudio);
        let policy = push_only.policy_for_roblox_path("game.ReplicatedStorage.Api");
        assert!(policy.allows(Direction::DiskToStudio));
        assert!(!policy.allows(Direction::StudioToDisk));

        let mut manual = config_with(vec![rule("src", "game.ReplicatedStorage.Shared")]);
        manual.tree.as_mut().unwrap()[0].mode = Some(SyncMode::Manual);
        // `manual` keeps the automatic paths quiet (they check the mode
        // separately), but an explicit `push`/`pull` must be able to write both
        // ways; reporting success while doing nothing was the old behavior.
        let policy = manual.policy_for_disk_path("src/Anything.luau");
        assert!(policy.allows(Direction::DiskToStudio));
        assert!(policy.allows(Direction::StudioToDisk));
    }

    #[test]
    fn watch_ignore_is_terminal_in_both_directions() {
        let mut config = config_with(vec![rule("src", "game.Workspace.Rovue")]);
        config.watch.ignore = vec!["**/*.spec.luau".to_string()];
        let ignored = config.policy_for_disk_path("src/UI/Button.spec.luau");
        assert_eq!(ignored.ignored_by.as_deref(), Some("**/*.spec.luau"));
        assert!(!ignored.allows(Direction::DiskToStudio));
        assert!(!ignored.allows(Direction::StudioToDisk));

        // Roblox instance names cannot carry the extension, so the same rule is
        // exercised through a directory pattern on the Studio side.
        let mut directory_rule = config.clone();
        directory_rule.watch.ignore = vec!["src/UI/**".to_string()];
        let roblox = directory_rule.policy_for_roblox_path("game.Workspace.Rovue.UI.Button");
        assert!(roblox.is_ignored());
        assert!(!roblox.allows(Direction::StudioToDisk));
    }

    #[test]
    fn tree_rule_ignore_patterns_apply_inside_the_rule_only() {
        let mut config = config_with(vec![
            rule("src", "game.Workspace.Rovue"),
            rule("vendor", "game.ReplicatedStorage.Vendor"),
        ]);
        config.tree.as_mut().unwrap()[0].ignore =
            IgnoreSpec::Patterns(vec!["**/*.bak".to_string()]);

        assert!(config.policy_for_disk_path("src/a.bak").is_ignored());
        assert!(!config.policy_for_disk_path("vendor/a.bak").is_ignored());
    }

    #[test]
    fn path_rules_override_the_tree_and_last_match_wins() {
        let mut config = config_with(vec![rule("src", "game.Workspace.Rovue")]);
        config.rules = vec![
            PathRule {
                pattern: "src/third_party/**".to_string(),
                mode: None,
                ownership: Some(Ownership::Vendor),
                ignore: IgnoreSpec::default(),
                depth: None,
                models: None,
                priority: None,
            },
            PathRule {
                pattern: "src/third_party/fork/**".to_string(),
                mode: None,
                ownership: Some(Ownership::Shared),
                ignore: IgnoreSpec::default(),
                depth: None,
                models: None,
                priority: None,
            },
            PathRule {
                pattern: "src/secrets/**".to_string(),
                mode: None,
                ownership: None,
                ignore: IgnoreSpec::Disabled(true),
                depth: None,
                models: None,
                priority: None,
            },
        ];

        let vendored = config.policy_for_disk_path("src/third_party/wally/x.luau");
        assert_eq!(vendored.ownership, Ownership::Vendor);
        assert!(!vendored.allows(Direction::StudioToDisk));

        let fork = config.policy_for_disk_path("src/third_party/fork/x.luau");
        assert_eq!(fork.ownership, Ownership::Shared);
        assert!(fork.allows(Direction::StudioToDisk));

        assert!(config
            .policy_for_disk_path("src/secrets/key.txt")
            .is_ignored());
    }

    #[test]
    fn longest_src_prefix_wins() {
        let config = config_with(vec![
            rule("src", "game.Workspace.Rovue"),
            rule("src/ui", "game.StarterGui.App"),
        ]);
        let policy = config.policy_for_disk_path("src/ui/Main.luau");
        assert_eq!(policy.rule_target.as_deref(), Some("StarterGui/App"));
        assert_eq!(policy.disk_relative, "src/ui/Main.luau");
    }

    #[test]
    fn missing_tree_falls_back_to_per_service_rules_and_is_reported() {
        let config: RovueConfig = serde_yaml::from_str("root: src\n").expect("parses");
        assert!(!config.has_explicit_tree());
        assert_eq!(config.effective_tree_rules().len(), 13);
        // The fallback still resolves a real service subtree.
        let policy = config.policy_for_disk_path("src/ReplicatedStorage/Shared/x.luau");
        assert_eq!(policy.rule_target.as_deref(), Some("ReplicatedStorage"));
    }

    #[test]
    fn no_rules_at_all_means_mirror_everything() {
        let config = config_with(Vec::new());
        let policy = config.policy_for_roblox_path("game.Anything");
        assert_eq!(policy.scope, Scope::Mirror);
        assert!(policy.allows(Direction::StudioToDisk));
    }

    #[test]
    fn unowned_paths_are_detected_and_a_whole_datamodel_rule_owns_everything() {
        let scoped = config_with(vec![rule("src", "game.Workspace.Rovue")]);
        assert_eq!(
            scoped.policy_for_disk_path("src/Other/x.luau").scope,
            Scope::Owned
        );
        assert_eq!(
            scoped.policy_for_roblox_path("game.Terrain").scope,
            Scope::Unowned
        );

        let everywhere = config_with(vec![rule("src", "game")]);
        assert_eq!(
            everywhere.policy_for_roblox_path("game.Terrain").scope,
            Scope::WholeDataModel
        );
    }

    #[test]
    fn written_yaml_is_indented_and_portable() {
        let config = RovueConfig::place_project(Some("Placed"));
        let yaml = config.to_yaml_string().unwrap();

        // Sequences belong under their key, not at column 0.
        assert!(yaml.contains("\n  - name: Workspace"), "got:\n{yaml}");
        // Paths are written with forward slashes, even on Windows.
        assert!(yaml.contains("src: src/Workspace"), "got:\n{yaml}");
        assert!(!yaml.contains('\\'), "got:\n{yaml}");
        // Sections stay separated by one blank line.
        assert!(
            yaml.contains("\ntree:\n  - name: Workspace"),
            "got:\n{yaml}"
        );

        // And the file we write is the file we can read back.
        let parsed: RovueConfig = serde_yaml::from_str(&yaml).expect("written config parses");
        assert_eq!(parsed.tree, config.tree);
        assert_eq!(parsed.root, config.root);
        assert_eq!(parsed, config);
    }

    #[test]
    fn project_name_falls_back_to_folder() {
        let temp = std::env::temp_dir().join("rovue-name-fallback");
        let _ = fs::create_dir_all(&temp);

        assert_eq!(
            RovueConfig::default_project(None).project_name(&temp),
            "rovue-name-fallback"
        );
        assert_eq!(
            RovueConfig::default_project(Some("explicit")).project_name(&temp),
            "explicit"
        );

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn a_known_config_loads_from_a_directory() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(
            dir.path().join("rovue.yaml"),
            "name: Known\nroot: src\ntree:\n  - src: src\n    target: game.Workspace.Rovue\n    ownership: shared\n    ignore: [\"**/*.bak\"]\n",
        )
        .expect("config written");

        let config = RovueConfig::load_from_dir(dir.path()).expect("a well-formed config loads");
        assert_eq!(config.name.as_deref(), Some("Known"));
    }

    #[test]
    fn a_tree_rule_without_src_maps_the_project_root() {
        let config: RovueConfig =
            serde_yaml::from_str("root: game\ntree:\n  - target: game.Workspace.Nodeal\n")
                .expect("a tree rule may omit src");

        assert_eq!(config.effective_tree_rules()[0].src, PathBuf::from("game"));
        assert_eq!(config.policy_for_disk_path("game/UI").scope, Scope::Owned);
        assert_eq!(
            config.policy_for_disk_path("docs/README.md").scope,
            Scope::Unowned,
            "omitting src maps the root, not every file in the project"
        );

        let watch = Path::new("/project/game");
        assert_eq!(
            crate::sync::SyncEngine::try_map_path_to_roblox(&watch.join("UI"), watch, &config),
            Some("game/Workspace/Nodeal/UI".to_string()),
            "a custom root must not be duplicated in the mapped path"
        );
    }

    #[test]
    fn a_tree_rule_without_src_uses_the_default_root() {
        let config: RovueConfig =
            serde_yaml::from_str("tree:\n  - target: game.Workspace.Nodeal\n")
                .expect("the default root is src");

        assert_eq!(config.root, PathBuf::from("src"));
        assert_eq!(config.effective_tree_rules()[0].src, PathBuf::from("src"));
    }

    #[test]
    fn a_workspace_project_without_src_maps_its_root() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write_project(
            root,
            "game",
            "root: content\ntree:\n  - target: game.Workspace.Folder\n",
        );

        let workspace = load_workspace(root).expect("workspace loads");
        let rule = &workspace.config.effective_tree_rules()[0];
        assert_eq!(rule.src, PathBuf::from("game/content"));
    }

    #[test]
    fn a_typo_in_a_tree_rule_is_accepted_and_left_to_check() {
        // Permissive by design: a typo must not stop the project from loading.
        // `rovue check` reports it as RV002 with a "did you mean" suggestion.
        let config = serde_yaml::from_str::<RovueConfig>(
            "name: Typo\ntree:\n  - srcc: src\n    target: game.Workspace.Rovue\n",
        )
        .expect("an unknown nested key is ignored here, reported by `rovue check`");
        let rule = &config.tree.expect("tree parsed")[0];
        assert_eq!(rule.target, "game.Workspace.Rovue");
        assert_eq!(
            rule.src,
            PathBuf::new(),
            "the typo leaves src at its default"
        );
    }

    #[test]
    fn a_typo_in_a_watch_block_is_accepted_and_left_to_check() {
        let config = serde_yaml::from_str::<RovueConfig>("watch:\n  debouncee: 2s\n")
            .expect("an unknown watch key is ignored here, reported by `rovue check`");
        assert_eq!(config.watch.debounce, Millis(DEFAULT_DEBOUNCE_MS));
    }

    #[test]
    fn a_bookkeeping_key_from_an_old_dev_file_is_ignored() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(
            dir.path().join("rovue.yaml"),
            "schemaVersion: 99\nroot: src\n",
        )
        .expect("config written");

        let config = RovueConfig::load_from_dir(dir.path())
            .expect("an unknown key is `rovue check`'s problem, not a load failure");
        assert_eq!(config.root, PathBuf::from("src"));
    }

    /// The top level stays permissive on purpose: an unknown key there is a
    /// *warning* with a did-you-mean suggestion (`RV002`), not a load failure,
    /// so `rovue check` can report every typo instead of stopping at the first.
    /// This test pins that documented exception.
    #[test]
    fn an_unknown_top_level_key_is_still_accepted_for_diagnostics() {
        let config: RovueConfig = serde_yaml::from_str("name: Permissive\nporrt: 7683\n")
            .expect("top-level stays lenient");
        assert_eq!(config.name.as_deref(), Some("Permissive"));
    }

    #[test]
    fn a_lone_tree_or_rules_entry_does_not_need_a_dash() {
        let config: RovueConfig = serde_yaml::from_str(
            "tree:\n  src: src\n  target: game.Workspace.Rovue\n\
             rules:\n  match: src/generated/**\n  ownership: vendor\n",
        )
        .expect("both forms parse");
        let tree = config.tree.expect("tree present");
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].target, "game.Workspace.Rovue");
        assert_eq!(config.rules.len(), 1);
        assert_eq!(config.rules[0].pattern, "src/generated/**");
        assert_eq!(config.rules[0].ownership, Some(Ownership::Vendor));
    }

    #[test]
    fn models_accepts_false_a_format_or_a_full_block() {
        let default: RovueConfig = serde_yaml::from_str("root: src\n").expect("defaults");
        let policy = default.policy_for_disk_path("src/Tool");
        assert_eq!(
            policy.models,
            Some(ModelsConfig::default()),
            "models are enabled by default, with rbxm/live"
        );

        let off: RovueConfig = serde_yaml::from_str("models: false\n").expect("models: false");
        assert!(off
            .models
            .as_ref()
            .expect("setting present")
            .resolved()
            .is_none());

        let on: RovueConfig = serde_yaml::from_str("models: true\n").expect("models: true");
        assert_eq!(
            on.models.as_ref().unwrap().resolved(),
            Some(ModelsConfig::default()),
            "the global default is rbxm/live"
        );

        let shorthand: RovueConfig = serde_yaml::from_str("models: rbxmx\n").expect("bare format");
        let resolved = shorthand.models.as_ref().unwrap().resolved().unwrap();
        assert_eq!(resolved.format, ModelFormat::Rbxmx);
        assert_eq!(resolved.write, ModelWrite::Live);

        let block: RovueConfig =
            serde_yaml::from_str("models:\n  format: rbxmx\n  write: onPull\n")
                .expect("full block");
        let resolved = block.models.as_ref().unwrap().resolved().unwrap();
        assert_eq!(resolved.format, ModelFormat::Rbxmx);
        assert_eq!(resolved.write, ModelWrite::OnPull);
    }

    #[test]
    fn a_later_rule_owns_the_models_policy_of_its_paths() {
        let config: RovueConfig = serde_yaml::from_str(
            "tree:\n\
             \x20 - src: src\n\
             \x20   target: game.ReplicatedStorage.Shared\n\
             \x20   models: false\n\
             rules:\n\
             \x20 - match: src/assets/**\n\
             \x20   models: rbxmx\n",
        )
        .expect("config parses");

        let asset = config.policy_for_disk_path("src/assets/Icon");
        assert_eq!(
            asset.models.map(|models| models.format),
            Some(ModelFormat::Rbxmx),
            "the path rule re-enables models for its own files"
        );

        let ordinary = config.policy_for_disk_path("src/scripts/Util");
        assert!(
            ordinary.models.is_none(),
            "paths outside the path rule keep the tree's refusal"
        );
    }

    #[test]
    fn depth_counts_from_the_rule_source_or_the_path_rule_prefix() {
        let tree: RovueConfig = serde_yaml::from_str(
            "tree:\n  - src: src\n    target: game.Workspace.Rovue\n    depth: 1\n",
        )
        .expect("depth parses");

        assert!(tree.policy_for_disk_path("src/Weapon").is_inside_rule());
        let grip = tree.policy_for_disk_path("src/Weapon/Grip");
        assert!(
            !grip.is_inside_rule(),
            "depth: 1 on src keeps the direct children of the source, not their own children"
        );
        assert!(grip.depth_exceeded, "level 2 is past depth: 1");
        assert_eq!(grip.scope, Scope::Unowned);

        let zero: RovueConfig = serde_yaml::from_str(
            "tree:\n  - src: src\n    target: game.Workspace.Rovue\n\
             rules:\n  - match: src/Weapon\n    depth: 0\n",
        )
        .expect("path depth parses");

        assert!(zero.policy_for_disk_path("src/Weapon").is_inside_rule());
        assert!(
            !zero
                .policy_for_disk_path("src/Weapon/Grip")
                .is_inside_rule(),
            "depth: 0 on src/Weapon keeps the directory but refuses its children"
        );
        assert!(
            zero.policy_for_disk_path("src/Other/Thing")
                .is_inside_rule(),
            "the path rule only constrains its own subtree"
        );
    }

    #[test]
    fn a_file_that_defines_its_directory_sits_at_the_directorys_level() {
        let zero: RovueConfig = serde_yaml::from_str(
            "tree:\n  - src: src\n    target: game.ReplicatedStorage.Global\n    depth: 0\n",
        )
        .expect("depth parses");

        // `depth: 0` manages the instance itself, so the files that describe
        // `src` are inside the rule, not below it.
        for file in [
            "src/init.luau",
            "src/init.server.luau",
            "src/meta.yaml",
            "src/pack.rbxm",
            "src/pack.rbxmx",
        ] {
            let policy = zero.policy_for_disk_path(file);
            assert!(
                !policy.depth_exceeded,
                "{file} defines the rule's own instance, so depth: 0 keeps it"
            );
            assert_eq!(
                policy.scope,
                Scope::Owned,
                "{file} is managed by the rule, not unowned"
            );
        }

        // A child is level 1: its own definition files are past `depth: 0`.
        for file in [
            "src/Foo/init.luau",
            "src/Foo/meta.yaml",
            "src/Foo/pack.rbxm",
        ] {
            assert!(
                zero.policy_for_disk_path(file).depth_exceeded,
                "{file} belongs to a child, which depth: 0 refuses"
            );
        }

        let one: RovueConfig = serde_yaml::from_str(
            "tree:\n  - src: src\n    target: game.ReplicatedStorage.Global\n    depth: 1\n",
        )
        .expect("depth parses");

        for file in [
            "src/Foo/init.luau",
            "src/Foo/meta.yaml",
            "src/Foo/pack.rbxm",
        ] {
            assert!(
                !one.policy_for_disk_path(file).depth_exceeded,
                "{file} defines a direct child, which depth: 1 keeps"
            );
        }
        for file in ["src/Foo/Bar/init.luau", "src/Foo/Bar.luau"] {
            assert!(
                one.policy_for_disk_path(file).depth_exceeded,
                "{file} is content of a direct child, which depth: 1 refuses"
            );
        }
    }

    #[test]
    fn depth_accepts_all_and_serializes_as_a_number_or_all() {
        let config: RovueConfig = serde_yaml::from_str("depth: all\n").expect("depth: all");
        assert_eq!(config.depth, Some(Depth::All));
        assert_eq!(serde_yaml::to_string(&config.depth).unwrap().trim(), "all");

        let one: RovueConfig = serde_yaml::from_str("depth: 1\n").expect("depth: 1");
        assert_eq!(one.depth, Some(Depth::Levels(1)));
        assert_eq!(serde_yaml::to_string(&one.depth).unwrap().trim(), "1");
    }

    #[test]
    fn a_schema_url_is_accepted_and_written_back() {
        let config: RovueConfig = serde_yaml::from_str(
            "$schema: https://rovue.dev/schema/v1/rovue.schema.json\nroot: src\n",
        )
        .expect("$schema is not an unknown key");
        assert_eq!(
            config.schema.as_deref(),
            Some("https://rovue.dev/schema/v1/rovue.schema.json")
        );
        assert!(config.to_yaml_string().unwrap().contains("$schema:"));
    }
}
