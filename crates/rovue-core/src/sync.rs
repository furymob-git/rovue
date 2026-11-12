use crate::config::RovueConfig;
use crate::protocol::{SyncAction, SyncPayload};
use crate::reflection::ReflectionEngine;
use crate::yaml::MetaFile;
use crate::Result;
use colored::Colorize;
use serde_json::{json, Map, Value};
use serde_yaml::Value as YamlValue;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ECHO_GUARD_DURATION: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
struct EchoGuard {
    expires_at: Instant,
    _transaction_id: Option<String>,
    expected_fingerprint: Option<u64>,
}

#[derive(Clone)]
pub struct SyncEngine {
    // These guards suppress filesystem events caused by a Studio-originated
    // write. They intentionally remain active for the full window so duplicate
    // Windows watcher events cannot escape on the second or third notification.
    echo_suppression: Arc<Mutex<HashMap<PathBuf, EchoGuard>>>,
}

impl Default for SyncEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SyncEngine {
    pub fn new() -> Self {
        Self {
            echo_suppression: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn lock_path(&self, path: &Path) {
        self.mark_written(path, None);
    }

    pub fn lock_path_with_transaction(&self, path: &Path, transaction_id: &str) {
        self.mark_written(path, Some(transaction_id));
    }

    pub fn mark_written(&self, path: &Path, transaction_id: Option<&str>) {
        if let Ok(mut map) = self.echo_suppression.lock() {
            map.insert(
                Self::echo_key(path),
                EchoGuard {
                    expires_at: Instant::now() + ECHO_GUARD_DURATION,
                    _transaction_id: transaction_id.map(str::to_string),
                    expected_fingerprint: Self::file_fingerprint(path),
                },
            );
        }
    }

    /// Guard a path that is about to be removed (or was just removed).
    ///
    /// The regular lock records the file's current fingerprint, which no longer
    /// matches once the file is gone, so a watcher removal event would drop the
    /// guard and be reported back as a user edit. A removal lock deliberately
    /// records no fingerprint: it covers the delete itself, and it must be
    /// taken *before* the removal so an event delivered immediately cannot
    /// slip through the gap.
    pub fn lock_removal(&self, path: &Path) {
        if let Ok(mut map) = self.echo_suppression.lock() {
            map.insert(
                Self::echo_key(path),
                EchoGuard {
                    expires_at: Instant::now() + ECHO_GUARD_DURATION,
                    _transaction_id: None,
                    expected_fingerprint: None,
                },
            );
        }
    }

    pub fn is_locked(&self, path: &Path) -> bool {
        if let Ok(mut map) = self.echo_suppression.lock() {
            let now = Instant::now();
            map.retain(|_, guard| guard.expires_at > now);
            let key = Self::echo_key(path);
            let Some(guard) = map.get(&key) else {
                return false;
            };
            let expected = guard.expected_fingerprint;
            if let Some(expected) = expected {
                if Self::file_fingerprint(path) != Some(expected) {
                    map.remove(&key);
                    return false;
                }
                // The file still holds what the server wrote, so this event is
                // the server's own write coming back. The window slides while
                // that holds: a write that takes longer than the window must
                // not leave the first files unguarded.
                if let Some(guard) = map.get_mut(&key) {
                    guard.expires_at = now + ECHO_GUARD_DURATION;
                }
            }
            true
        } else {
            false
        }
    }

    pub fn unlock_path(&self, path: &Path) {
        if let Ok(mut map) = self.echo_suppression.lock() {
            map.remove(&Self::echo_key(path));
        }
    }

    pub fn normalize_path_str(p: &Path) -> String {
        let s = p.display().to_string().replace('\\', "/");
        let s = s
            .strip_prefix("//?/")
            .or_else(|| s.strip_prefix("\\\\?\\"))
            .unwrap_or(&s);
        s.trim_matches('/').to_string()
    }

    /// Key under which the echo guard remembers a path.
    ///
    /// The two sides of the guard spell paths differently: the server writes
    /// through [`Self::map_roblox_to_disk`], which returns paths relative to the
    /// project root (`src/Lighting/meta.yaml`), while the watcher reports
    /// absolute ones (`C:/project/src/Lighting/meta.yaml`). Comparing the raw
    /// strings meant a Studio-originated write never matched its own watcher
    /// event, so every pull was mirrored straight back to Studio.
    fn echo_key(path: &Path) -> PathBuf {
        PathBuf::from(Self::absolute_norm(path))
    }

    /// Normalizes a path and, when the filesystem can resolve it, collapses
    /// `..` and normalizes the drive-letter case. Watchers report absolute
    /// paths while `rovue.yaml` stores `root:` relatively, so every comparison
    /// below has to happen between two absolute forms.
    fn resolved_norm(path: &Path) -> String {
        // Resolve the longest existing ancestor, then re-append the rest. A
        // deleted file cannot be canonicalized at all, and falling back to its
        // literal spelling produced a *different* key than the one recorded
        // while it existed (`/var` vs `/private/var` on macOS, a UNC prefix on
        // Windows), so the delete's own watcher event escaped its guard.
        Self::normalize_path_str(&Self::resolve_existing_ancestor(path))
    }

    fn resolve_existing_ancestor(path: &Path) -> PathBuf {
        let mut existing = path.to_path_buf();
        let mut suffix: Vec<std::ffi::OsString> = Vec::new();
        loop {
            if let Ok(resolved) = fs::canonicalize(&existing) {
                let mut result = resolved;
                for part in suffix.iter().rev() {
                    result.push(part);
                }
                return result;
            }
            match (existing.parent(), existing.file_name()) {
                (Some(parent), Some(name)) => {
                    suffix.push(name.to_os_string());
                    existing = parent.to_path_buf();
                }
                _ => return path.to_path_buf(),
            }
        }
    }

    /// Absolute normalized form of a path, resolving relative paths against the
    /// process working directory first.
    fn absolute_norm(path: &Path) -> String {
        let norm = Self::normalize_path_str(path);
        if Path::new(&norm).is_absolute() {
            Self::resolved_norm(path)
        } else {
            let current = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            Self::resolved_norm(&current.join(path))
        }
    }

    /// Returns the part of `dir` below `root`, or `None` when `dir` is not
    /// inside `root`. An empty string means `dir` *is* `root`.
    fn relative_under(dir_norm: &str, root_norm: &str) -> Option<String> {
        let dir = dir_norm.trim_matches('/');
        let root = root_norm.trim_matches('/');
        if root.is_empty() {
            return Some(dir.to_string());
        }
        if dir == root {
            return Some(String::new());
        }
        if let Some(rest) = dir.strip_prefix(&format!("{root}/")) {
            return Some(rest.to_string());
        }
        // Windows paths are case-insensitive and the drive letter is not always
        // spelled the same way by every API.
        if cfg!(windows) {
            let dir_lower = dir.to_lowercase();
            let root_lower = root.to_lowercase();
            if dir_lower == root_lower {
                return Some(String::new());
            }
            if let Some(rest) = dir_lower.strip_prefix(&format!("{root_lower}/")) {
                let start = dir.len().saturating_sub(rest.len());
                return Some(dir[start..].to_string());
            }
        }
        None
    }

    /// True when `dir_path` is the watch directory itself or lives inside it.
    ///
    /// The watcher must drop anything else: `map_path_to_roblox` cannot map a
    /// path it does not own, and the permissive fallback would broadcast a raw
    /// absolute path to Studio (`game/C:/Users/.../src/Workspace`).
    pub fn path_is_inside_watch_dir(dir_path: &Path, watch_dir: &Path) -> bool {
        Self::relative_under(
            &Self::absolute_norm(dir_path),
            &Self::absolute_norm(watch_dir),
        )
        .is_some()
    }

    pub(crate) fn file_fingerprint(path: &Path) -> Option<u64> {
        let bytes = fs::read(path).ok()?;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        Some(hasher.finish())
    }

    /// Map a directory inside the watch directory to its Roblox path.
    ///
    /// An empty result means the path has no Roblox counterpart, which is the
    /// case for everything outside the watch directory. The old permissive
    /// fallback returned the raw path instead, so Studio received
    /// `game/Workspace/C:/Users/.../src/Lighting` and materialized the disk
    /// layout as `Folder` chains; every caller drops an empty path and
    /// [`Self::is_valid_roblox_path`] refuses it as well.
    pub fn map_path_to_roblox(dir_path: &Path, watch_dir: &Path, config: &RovueConfig) -> String {
        Self::try_map_path_to_roblox(dir_path, watch_dir, config).unwrap_or_default()
    }

    /// [`Self::map_path_to_roblox`] without the empty fallback: `None` means
    /// "this path is not part of the project".
    pub fn try_map_path_to_roblox(
        dir_path: &Path,
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> Option<String> {
        let dir_norm = Self::absolute_norm(dir_path);
        let watch_absolute = Self::absolute_norm(watch_dir);

        // Both sides are absolute so a relative `root: src` still matches the
        // absolute paths the watcher reports. Without this, running the server
        // with `--watch-dir ../project/src` broadcast every change as
        // `game/C:/Users/.../src/<Service>`, which Studio can only answer with a
        // flood of failed `Instance.new` calls.
        let relative_to_spelled_watch = || {
            let watch_norm = Self::normalize_path_str(watch_dir);
            if watch_norm.is_empty() {
                // An empty root "contains" every path, absolute ones included:
                // there is nothing meaningful to be relative to.
                return None;
            }
            Self::relative_under(&dir_norm, &watch_norm)
        };

        let rel_clean_str =
            Self::relative_under(&dir_norm, &watch_absolute).or_else(relative_to_spelled_watch)?;

        let rel_clean = rel_clean_str.trim_matches('/');

        // `rule.src` is project-relative, while `rel_clean` is relative to the
        // watch directory (normally `<project>/<root>`). Strip the project root
        // first, so a custom `root: game` behaves like the default `src`
        // instead of falling through to the unqualified `game/...` fallback.
        let root_clean = config.root.display().to_string().replace('\\', "/");
        let root_clean = root_clean.trim_matches('/');
        let root_clean = if root_clean == "." { "" } else { root_clean };

        let sync_rules = config.effective_tree_rules();
        for rule in sync_rules {
            let target = rule.target.trim().replace('.', "/");
            let rule_src = rule.src.display().to_string().replace('\\', "/");
            let rule_src_clean = rule_src.trim_matches('/');
            let rule_src_relative = if rule_src_clean == "."
                || rule_src_clean.is_empty()
                || (!root_clean.is_empty() && rule_src_clean == root_clean)
            {
                ""
            } else if !root_clean.is_empty()
                && rule_src_clean.starts_with(&format!("{}/", root_clean))
            {
                rule_src_clean
                    .strip_prefix(&format!("{}/", root_clean))
                    .unwrap_or(rule_src_clean)
            } else {
                rule_src_clean
            };

            if rule_src_relative.is_empty() {
                if rel_clean.is_empty() {
                    return Some(target);
                } else {
                    return Some(format!("{}/{}", target, rel_clean));
                }
            } else if rel_clean == rule_src_relative
                || rel_clean.starts_with(&format!("{}/", rule_src_relative))
            {
                let sub = rel_clean
                    .strip_prefix(rule_src_relative)
                    .unwrap_or(rel_clean)
                    .trim_matches('/');
                if sub.is_empty() {
                    return Some(target);
                } else {
                    return Some(format!("{}/{}", target, sub));
                }
            }
        }

        if rel_clean.is_empty() {
            Some("game".to_string())
        } else {
            Some(format!("game/{}", rel_clean))
        }
    }

    /// Tell the user which paths were skipped, on the console.
    ///
    /// These reports used to go through `warn!`, which no CLI run ever printed:
    /// the crate logs through `tracing`, and no subscriber is installed. A place
    /// slowly filling with `Folder` chains named after a disk path therefore
    /// looked like normal operation, which is exactly the report that would have
    /// explained it.
    pub(crate) fn report_skipped_paths(label: &str, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        println!(
            "{} {} path(s) the project does not sync:",
            "[sync:skip]".yellow().bold(),
            label.bold()
        );
        for path in paths.iter().take(5) {
            println!("  {}", path.dimmed());
        }
        if paths.len() > 5 {
            println!("  … and {} more", paths.len() - 5);
        }
    }

    /// True when a path can describe instances in the DataModel.
    ///
    /// Paths travel slash-separated, so every segment has to be a name Roblox
    /// can hold. A drive prefix (`C:`), a Windows separator or a `..` segment
    /// means the string is a filesystem path that leaked into the sync; sending
    /// it to Studio rebuilds the disk layout as instance names, and writing it
    /// to disk scatters the project outside its watch directory.
    ///
    /// Only filesystem shapes are refused, so an exotic-but-legal name (a space,
    /// non-ASCII text, a colon that is not a drive prefix) still syncs.
    pub fn is_valid_roblox_path(roblox_path: &str) -> bool {
        let trimmed = roblox_path.trim();
        // A Roblox path is always relative to the DataModel. A leading separator
        // means a filesystem path leaked through, on POSIX (`/tmp/...`) as much
        // as on Windows (`C:\...`).
        if trimmed.starts_with('/') || trimmed.starts_with('\\') {
            return false;
        }
        let body = trimmed
            .strip_prefix("game/")
            .or_else(|| trimmed.strip_prefix("DataModel/"))
            .unwrap_or(trimmed)
            .trim_matches('/');

        if body.is_empty() || body == "game" || body == "DataModel" {
            // The DataModel root is never an instance to create, update or
            // delete, so a payload that stops there carries nothing to apply.
            return false;
        }

        body.split('/').all(|segment| {
            if segment.is_empty() || segment == "." || segment == ".." {
                return false;
            }
            let bytes = segment.as_bytes();
            // `C:` / `c:` — a drive letter, not an instance name.
            if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
                return false;
            }
            !segment.chars().any(|c| c == '\\' || c.is_control())
        })
    }

    pub fn sanitize_path_segment(segment: &str) -> String {
        let sanitized = segment.replace(['<', '>', ':', '"', '|', '?', '*'], "_");

        let trimmed = sanitized.trim_end_matches([' ', '.']);
        if trimmed.is_empty() {
            "Unnamed".to_string()
        } else {
            let upper = trimmed.to_ascii_uppercase();
            if matches!(
                upper.as_str(),
                "CON"
                    | "PRN"
                    | "AUX"
                    | "NUL"
                    | "COM1"
                    | "COM2"
                    | "COM3"
                    | "COM4"
                    | "COM5"
                    | "COM6"
                    | "COM7"
                    | "COM8"
                    | "COM9"
                    | "LPT1"
                    | "LPT2"
                    | "LPT3"
                    | "LPT4"
                    | "LPT5"
                    | "LPT6"
                    | "LPT7"
                    | "LPT8"
                    | "LPT9"
            ) {
                format!("{}_", trimmed)
            } else {
                trimmed.to_string()
            }
        }
    }

    pub fn sanitize_relative_path(path: &Path) -> PathBuf {
        let mut result = PathBuf::new();
        for component in path.components() {
            match component {
                std::path::Component::Normal(os_str) => {
                    let name = os_str.to_string_lossy();
                    result.push(Self::sanitize_path_segment(&name));
                }
                // Never allow a Roblox-provided path to escape the watch root
                // through `..`, a drive prefix, or a rooted component.
                std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_) => {
                    continue;
                }
                std::path::Component::CurDir => {}
            }
        }
        result
    }

    pub fn map_roblox_to_disk(
        roblox_path: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> PathBuf {
        let norm_full = roblox_path.replace('.', "/");
        let norm_clean = norm_full
            .trim_start_matches("game/")
            .trim_start_matches("DataModel/")
            .trim_matches('/')
            .to_string();

        let sync_rules = config.effective_tree_rules();
        for rule in sync_rules {
            let target_full = rule.target.replace('.', "/");
            let target_clean = if target_full == "game" || target_full == "DataModel" {
                String::new()
            } else {
                target_full
                    .trim_start_matches("game/")
                    .trim_start_matches("DataModel/")
                    .trim_matches('/')
                    .to_string()
            };

            // A Roblox path can carry a filesystem prefix
            // (`Workspace/C:/Users/.../src/Thing`). `Path::join` replaces the
            // base as soon as the argument is absolute, so the piece coming from
            // Studio is sanitized (that drops drive prefixes and `..`) before it
            // is appended: otherwise the writer creates files outside the
            // project, and the next push rebuilds that stray tree in Studio.
            let sub_rel = Self::sanitize_relative_path(Path::new(&norm_clean));

            if target_clean.is_empty() {
                let p = if rule.src == Path::new(".") || rule.src.as_os_str().is_empty() {
                    sub_rel
                } else {
                    rule.src.join(sub_rel)
                };
                return Self::sanitize_relative_path(&p);
            } else if norm_clean == target_clean {
                return Self::sanitize_relative_path(&rule.src);
            } else if norm_clean.starts_with(&format!("{}/", target_clean)) {
                let sub = norm_clean
                    .strip_prefix(&format!("{}/", target_clean))
                    .unwrap_or("")
                    .trim_matches('/');
                let p = rule.src.join(Self::sanitize_relative_path(Path::new(sub)));
                return Self::sanitize_relative_path(&p);
            }
        }

        let p = watch_dir.join(Self::sanitize_relative_path(Path::new(&norm_clean)));
        Self::sanitize_relative_path(&p)
    }

    /// Convert an Instance reference stored relative to the workspace into the
    /// Roblox path used on the wire. Disk metadata stays editor-friendly while
    /// the Studio plugin receives a resolvable DataModel path.
    pub fn instance_reference_to_roblox(
        reference: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> String {
        let reference = reference.trim().replace('\\', "/");
        if reference.is_empty() {
            return String::new();
        }
        if reference.starts_with("game/") || reference.starts_with("DataModel/") {
            return reference;
        }

        let watch_rel = Self::workspace_relative_path(watch_dir);
        for rule in config.effective_tree_rules() {
            let source = Self::relative_path_string(&rule.src);
            let candidate_prefix = if source == "." || source.is_empty() {
                watch_rel.clone()
            } else if !watch_rel.is_empty() && !source.starts_with(&watch_rel) {
                format!(
                    "{}/{}",
                    watch_rel.trim_matches('/'),
                    source.trim_matches('/')
                )
            } else {
                source.trim_matches('/').to_string()
            };
            let candidate_prefix = candidate_prefix.trim_matches('/').to_string();

            if candidate_prefix.is_empty() {
                return Self::join_roblox_path(&rule.target, &reference);
            }
            if reference == candidate_prefix {
                return Self::join_roblox_path(&rule.target, "");
            }
            if let Some(suffix) = reference.strip_prefix(&format!("{candidate_prefix}/")) {
                return Self::join_roblox_path(&rule.target, suffix);
            }
        }

        reference
    }

    /// Convert a Roblox Instance reference received from Studio back into the
    /// workspace-relative representation used by meta.yaml.
    pub fn instance_reference_to_workspace(
        reference: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> String {
        let reference = reference.trim().replace(['\\', '.'], "/");
        if reference.is_empty() {
            return reference;
        }

        let normalized = reference
            .trim_start_matches("game/")
            .trim_start_matches("DataModel/")
            .trim_matches('/');
        let watch_rel = Self::workspace_relative_path(watch_dir);
        for rule in config.effective_tree_rules() {
            let target_full = Self::relative_path_string(Path::new(&rule.target.replace('.', "/")));
            let target = if target_full == "game" || target_full == "DataModel" {
                String::new()
            } else {
                target_full
                    .trim_start_matches("game/")
                    .trim_start_matches("DataModel/")
                    .trim_matches('/')
                    .to_string()
            };
            let source = Self::relative_path_string(&rule.src);
            let source = if source == "." || source.is_empty() {
                watch_rel.clone()
            } else if !watch_rel.is_empty() && !source.starts_with(&watch_rel) {
                format!(
                    "{}/{}",
                    watch_rel.trim_matches('/'),
                    source.trim_matches('/')
                )
            } else {
                source
            };
            let source = source.trim_matches('/');

            if target.is_empty() {
                return Self::join_workspace_path(source, normalized);
            }
            if normalized == target {
                return source.to_string();
            }
            if let Some(suffix) = normalized.strip_prefix(&format!("{target}/")) {
                return Self::join_workspace_path(source, suffix);
            }
        }

        reference
    }

    pub fn map_instance_properties_to_roblox(
        properties: &BTreeMap<String, YamlValue>,
        class_name: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> BTreeMap<String, YamlValue> {
        properties
            .iter()
            .filter(|(key, _)| !ReflectionEngine::is_shadowed_property(class_name, key.as_str()))
            .map(|(key, value)| {
                let value = if ReflectionEngine::get_property_type(class_name, key).as_deref()
                    == Some("Instance")
                {
                    match value {
                        YamlValue::String(reference) => YamlValue::String(
                            Self::instance_reference_to_roblox(reference, watch_dir, config),
                        ),
                        _ => value.clone(),
                    }
                } else {
                    value.clone()
                };
                (key.clone(), value)
            })
            .collect()
    }

    pub fn instance_property_types(
        properties: &BTreeMap<String, YamlValue>,
        class_name: &str,
    ) -> BTreeMap<String, String> {
        // The plugin needs declared types whenever Studio reports a nil/default
        // value (for example CustomPhysicalProperties) or a compatible Roblox
        // representation (Font can otherwise look like EnumItem). Advertise all
        // reflected property types rather than only Instance references.
        properties
            .keys()
            .filter_map(|key| {
                ReflectionEngine::get_property_type(class_name, key)
                    .map(|type_name| (key.clone(), type_name))
            })
            .collect()
    }

    pub fn map_instance_properties_to_workspace(
        properties: &mut Map<String, Value>,
        class_name: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) {
        for (key, value) in properties.iter_mut() {
            if ReflectionEngine::get_property_type(class_name, key).as_deref() == Some("Instance") {
                if let Some(reference) = value.as_str() {
                    *value = Value::String(Self::instance_reference_to_workspace(
                        reference, watch_dir, config,
                    ));
                }
            }
        }
    }

    fn workspace_relative_path(path: &Path) -> String {
        let workspace = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            workspace.join(path)
        };
        Self::relative_path_string(absolute.strip_prefix(&workspace).unwrap_or(&absolute))
    }

    fn relative_path_string(path: &Path) -> String {
        path.to_string_lossy()
            .replace('\\', "/")
            .trim_matches('/')
            .to_string()
    }

    fn join_roblox_path(target: &str, suffix: &str) -> String {
        let target = target
            .trim()
            .replace('.', "/")
            .trim_matches('/')
            .to_string();
        let suffix = suffix.trim_matches('/');
        if suffix.is_empty() {
            target
        } else if target.is_empty() {
            suffix.to_string()
        } else {
            format!("{target}/{suffix}")
        }
    }

    fn join_workspace_path(prefix: &str, suffix: &str) -> String {
        let prefix = prefix.trim_matches('/');
        let suffix = suffix.trim_matches('/');
        if prefix.is_empty() {
            suffix.to_string()
        } else if suffix.is_empty() {
            prefix.to_string()
        } else {
            format!("{prefix}/{suffix}")
        }
    }

    pub fn process_file_change_with_config(
        &self,
        path: &Path,
        base_dir: &Path,
        config: &RovueConfig,
    ) -> Result<Option<SyncPayload>> {
        if self.is_locked(path) {
            return Ok(None);
        }

        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let roblox_path = Self::map_path_to_roblox(parent, base_dir, config);

        if filename == "init.luau" {
            let content = fs::read_to_string(path)?;
            let payload = SyncPayload::new(
                SyncAction::UpdateScript,
                json!({
                    "path": roblox_path,
                    "content": content
                }),
            );
            return Ok(Some(payload));
        }

        if filename == "meta.yaml" {
            let meta = MetaFile::load_from_file(path)?;
            let payload = SyncPayload::new(
                SyncAction::CreateInstance,
                json!({
                    "path": roblox_path,
                    "ClassName": meta.class_name,
                    "Properties": Self::map_instance_properties_to_roblox(&meta.properties, &meta.class_name, base_dir, config),
                    "PropertyTypes": Self::instance_property_types(&meta.properties, &meta.class_name),
                    "Attributes": meta.attributes.unwrap_or_default(),
                    "Tags": meta.tags.unwrap_or_default()
                }),
            );
            return Ok(Some(payload));
        }

        Ok(None)
    }

    pub fn process_file_remove_with_config(
        &self,
        path: &Path,
        base_dir: &Path,
        config: &RovueConfig,
    ) -> Result<Option<SyncPayload>> {
        if self.is_locked(path) {
            return Ok(None);
        }

        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        // Removing the last pieces of an instance (its directory is gone) must
        // remove the Studio instance deterministically, no matter which child
        // file the platform reports first. Otherwise a deleted script folder
        // can survive in Studio as an empty script.
        if filename == "init.luau" || filename == "meta.yaml" {
            let parent = path.parent().unwrap_or_else(|| Path::new("."));
            if !parent.exists() {
                let roblox_path = Self::map_path_to_roblox(parent, base_dir, config);
                let payload = SyncPayload::new(
                    SyncAction::RemoveInstance,
                    json!({
                        "path": roblox_path
                    }),
                );
                return Ok(Some(payload));
            }
            if filename == "init.luau" {
                let roblox_path = Self::map_path_to_roblox(parent, base_dir, config);
                let payload = SyncPayload::new(
                    SyncAction::UpdateScript,
                    json!({
                        "path": roblox_path,
                        "content": ""
                    }),
                );
                return Ok(Some(payload));
            }
            // Deleting meta.yaml alone does not remove a directory instance.
            return Ok(None);
        }

        // The watcher is the authoritative classifier for removed paths (it
        // knows whether a Remove event was for a folder, a file, or something
        // unknown). By the time we reach here the path is almost always gone, so
        // we can only reject names that can never be instance containers: hidden
        // files (`.DS_Store`) and editor backups (`foo~`). Anything else --
        // including names containing dots, such as `Map_v1.2` -- is treated as a
        // removed instance directory. This also means a RemoveKind::Any
        // extensionless stray file (e.g. `readme`) can still leak through as a
        // RemoveInstance; that residual is accepted because closing it fully
        // would require type information we no longer have after deletion.
        let looks_like_stray_file = filename.starts_with('.') || filename.ends_with('~');
        if looks_like_stray_file {
            return Ok(None);
        }

        let roblox_path = Self::map_path_to_roblox(path, base_dir, config);
        if roblox_path.is_empty() || !Self::is_valid_roblox_path(&roblox_path) {
            return Ok(None);
        }
        let payload = SyncPayload::new(
            SyncAction::RemoveInstance,
            json!({
                "path": roblox_path
            }),
        );
        Ok(Some(payload))
    }

    pub fn process_file_change(&self, path: &Path) -> Result<Option<SyncPayload>> {
        let dummy_config = RovueConfig::default_project(None);
        let base_dir = path.ancestors().nth(2).unwrap_or(Path::new("."));
        self.process_file_change_with_config(path, base_dir, &dummy_config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TreeRule;

    /// An absolute path shaped exactly like the ones a filesystem walk leaks
    /// into a Studio path — drive letter, separators, the lot.
    ///
    /// Built here rather than written out: the shape is what the guard has to
    /// refuse, and a literal would bake one particular machine into the suite.
    fn leaked_filesystem_path() -> String {
        std::env::temp_dir()
            .join("rovue-sync-leak")
            .join("src")
            .join("Lighting")
            .to_string_lossy()
            .replace('\\', "/")
    }

    #[test]
    fn sanitize_relative_path_rejects_parent_dir_escapes() {
        assert_eq!(
            SyncEngine::sanitize_relative_path(Path::new("../../etc/passwd")),
            PathBuf::from("etc/passwd")
        );
        assert_eq!(
            SyncEngine::sanitize_relative_path(Path::new("a/../../b")),
            PathBuf::from("a/b")
        );
    }

    #[test]
    fn removing_files_from_a_deleted_instance_directory_emits_remove_instance() {
        let temp = tempfile::tempdir().unwrap();
        let watch_dir = temp.path().join("src");
        let instance_dir = watch_dir.join("Thing");
        fs::create_dir_all(&instance_dir).unwrap();
        fs::write(instance_dir.join("init.luau"), "print(1)").unwrap();
        fs::remove_dir_all(&instance_dir).unwrap();

        let config = RovueConfig::default_project(Some("Removal"));
        let engine = SyncEngine::new();
        for file in ["init.luau", "meta.yaml"] {
            let payload = engine
                .process_file_remove_with_config(&instance_dir.join(file), &watch_dir, &config)
                .unwrap()
                .expect("a removed instance file should emit a payload");
            assert_eq!(payload.action, SyncAction::RemoveInstance);
        }
    }

    #[test]
    fn imported_root_rule_maps_paths_from_watch_directory() {
        let mut config = RovueConfig::default_project(Some("Imported"));
        config.tree = Some(vec![TreeRule::mapped(".", "game")]);

        assert_eq!(
            SyncEngine::map_path_to_roblox(
                Path::new("src/ReplicatedStorage/Shared"),
                Path::new("src"),
                &config
            ),
            "game/ReplicatedStorage/Shared"
        );
    }

    #[test]
    fn watch_directories_with_dot_segments_still_map_absolute_paths() {
        // `rovue serve --watch-dir ../project/src` (and the equivalent relative
        // `root:` spelling) used to defeat the prefix comparison, so every disk
        // change was broadcast as `game/C:/.../src/Workspace` and Studio replied
        // with a flood of failed `Instance.new` calls.
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let watch_dir = project.join("src");
        let instance_dir = watch_dir.join("Workspace");
        fs::create_dir_all(instance_dir.join("Baseplate")).unwrap();
        fs::create_dir_all(project.join("nested")).unwrap();
        let messier_watch = project.join("nested").join("..").join("src");

        let config = RovueConfig::default_project(Some("Messy"));

        assert_eq!(
            SyncEngine::map_path_to_roblox(&instance_dir, &messier_watch, &config),
            "Workspace"
        );
        assert_eq!(
            SyncEngine::map_path_to_roblox(
                &instance_dir.join("Baseplate"),
                &messier_watch,
                &config
            ),
            "Workspace/Baseplate"
        );
        assert!(SyncEngine::path_is_inside_watch_dir(
            &instance_dir,
            &messier_watch
        ));
        assert!(!SyncEngine::path_is_inside_watch_dir(
            &project.join("somewhere-else"),
            &messier_watch
        ));
    }

    #[test]
    fn paths_outside_the_watch_directory_have_no_roblox_path() {
        // Regression: the permissive fallback returned the raw path, so Studio
        // received `game/Workspace/C:/Users/.../src/Lighting` and built the whole
        // Windows tree as Folder chains inside Workspace.
        let temp = tempfile::tempdir().unwrap();
        let watch = temp.path().join("src");
        fs::create_dir_all(watch.join("Lighting")).unwrap();
        let outside = temp.path().join("elsewhere").join("Lighting");
        fs::create_dir_all(&outside).unwrap();

        let config = RovueConfig::default_project(Some("Outside"));

        assert!(SyncEngine::try_map_path_to_roblox(&outside, &watch, &config).is_none());
        assert_eq!(
            SyncEngine::map_path_to_roblox(&outside, &watch, &config),
            ""
        );

        let mapped = SyncEngine::map_path_to_roblox(&outside, &watch, &config);
        assert!(!mapped.contains(':'));
        assert!(!SyncEngine::is_valid_roblox_path(&mapped));
        assert!(
            !SyncEngine::path_is_inside_watch_dir(&outside, &watch),
            "a path outside the watch directory is never synced"
        );

        // Paths inside it keep mapping exactly as before.
        assert_eq!(
            SyncEngine::map_path_to_roblox(&watch.join("Lighting"), &watch, &config),
            "Lighting"
        );
    }

    #[test]
    fn roblox_path_validation_refuses_filesystem_leaks() {
        for path in [
            "Workspace/Part",
            "game/Lighting/Atmosphere",
            "game/ReplicatedStorage/Shared",
            "game/Workspace/Space Ünicode",
            "Players",
            // A colon that is not a drive prefix is a legal name.
            "game/Workspace/xa:b",
        ] {
            assert!(
                SyncEngine::is_valid_roblox_path(path),
                "{path} is a real path"
            );
        }

        let leaked = leaked_filesystem_path();
        for path in [
            String::new(),
            "game".to_string(),
            "game/".to_string(),
            "C:".to_string(),
            leaked.clone(),
            "Workspace/C:".to_string(),
            format!("Workspace/{leaked}/Atmosphere"),
            format!("Workspace\\{}", leaked.replace('/', "\\")),
            "Workspace/../etc".to_string(),
            "Workspace/.".to_string(),
            "Workspace//Part".to_string(),
        ] {
            assert!(
                !SyncEngine::is_valid_roblox_path(&path),
                "{path} must not reach Studio"
            );
        }
    }

    #[test]
    fn studio_paths_with_a_drive_prefix_stay_inside_the_watch_directory() {
        // `Path::join` replaces the base with an absolute argument, so a Studio
        // path carrying a drive prefix used to be written outside the project
        // (and then pushed back into Studio as a stray tree).
        let config = RovueConfig::default_project(Some("DriveLetters"));

        let mapped = SyncEngine::map_roblox_to_disk(
            &format!("game/Workspace/{}", leaked_filesystem_path()),
            Path::new("src"),
            &config,
        );
        assert!(
            !mapped.is_absolute(),
            "{mapped:?} must stay relative to the project root"
        );
        assert!(
            mapped.starts_with("src"),
            "{mapped:?} must stay inside the watch directory"
        );
        assert!(!mapped.to_string_lossy().contains(':'));
    }

    #[test]
    fn relative_watch_directories_match_absolute_watcher_paths() {
        let current = std::env::current_dir().unwrap();

        assert!(SyncEngine::path_is_inside_watch_dir(
            &current.join("content").join("Workspace"),
            Path::new("content")
        ));
        assert!(!SyncEngine::path_is_inside_watch_dir(
            &current.join("src").join("Workspace"),
            Path::new("content")
        ));
        assert_eq!(
            SyncEngine::map_path_to_roblox(
                &current.join("content").join("Workspace"),
                Path::new("content"),
                &RovueConfig::default_project(Some("Relative"))
            ),
            "Workspace"
        );
    }

    #[test]
    fn a_removal_lock_still_matches_the_path_once_it_is_gone() {
        let engine = SyncEngine::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meta.yaml");
        std::fs::write(&path, "ClassName: Part\n").unwrap();

        engine.lock_removal(&path);
        std::fs::remove_file(&path).unwrap();

        assert!(
            engine.is_locked(&path),
            "the delete's own watcher event must be suppressed"
        );
        engine.unlock_path(&path);
        assert!(!engine.is_locked(&path));
    }

    #[cfg(windows)]
    #[test]
    fn echo_guard_suppresses_duplicate_windows_watcher_events() {
        let engine = SyncEngine::new();
        engine.lock_path(Path::new("C:/Project/src/NicePart/meta.yaml"));

        let watcher_path = Path::new(r"\\?\C:\Project\src\NicePart\meta.yaml");
        assert!(engine.is_locked(watcher_path));
        assert!(engine.is_locked(watcher_path));

        engine.unlock_path(watcher_path);
        assert!(!engine.is_locked(watcher_path));
    }

    #[test]
    fn echo_guard_matches_relative_locks_against_absolute_watcher_paths() {
        // `map_roblox_to_disk` hands the writer a path relative to the project
        // root; the watcher always reports an absolute one. Both have to resolve
        // to the same guard key or a pull bounces back into Studio.
        let absolute = std::env::current_dir()
            .unwrap()
            .join("src")
            .join("Lighting")
            .join("meta.yaml");
        let relative = Path::new("src/Lighting/meta.yaml");

        let engine = SyncEngine::new();
        engine.lock_path(relative);
        assert!(engine.is_locked(&absolute));

        engine.lock_path(&absolute);
        assert!(engine.is_locked(relative));
    }

    #[test]
    fn echo_guard_allows_a_real_file_change_during_the_guard_window() {
        let path = std::env::temp_dir().join(format!("rovue-echo-{}", uuid::Uuid::new_v4()));
        fs::write(&path, "before").unwrap();
        let engine = SyncEngine::new();
        engine.lock_path(&path);
        fs::write(&path, "real user edit").unwrap();
        assert!(!engine.is_locked(&path));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn instance_reference_round_trips_between_workspace_and_roblox_paths() {
        let mut config = RovueConfig::default_project(Some("InstanceRefs"));
        config.tree = Some(vec![TreeRule::mapped(
            "src/Shared",
            "game.ReplicatedStorage.Shared",
        )]);

        let roblox_path = SyncEngine::instance_reference_to_roblox(
            "src/Shared/Assets/Sound",
            Path::new("src"),
            &config,
        );
        assert_eq!(roblox_path, "game/ReplicatedStorage/Shared/Assets/Sound");
        assert_eq!(
            SyncEngine::instance_reference_to_workspace(&roblox_path, Path::new("src"), &config),
            "src/Shared/Assets/Sound"
        );
    }

    #[test]
    fn default_root_instance_reference_round_trips() {
        let config = RovueConfig::default_project(Some("DefaultRefs"));
        assert_eq!(
            SyncEngine::instance_reference_to_roblox(
                "src/Workspace/Target",
                Path::new("src"),
                &config,
            ),
            "Workspace/Target"
        );
        assert_eq!(
            SyncEngine::instance_reference_to_workspace(
                "Workspace/Target",
                Path::new("src"),
                &config,
            ),
            "src/Workspace/Target"
        );
        assert_eq!(
            SyncEngine::instance_reference_to_workspace(
                "game/Workspace/Target",
                Path::new("src"),
                &config,
            ),
            "src/Workspace/Target"
        );
    }

    #[test]
    fn multiple_sync_rules_keep_paths_isolated() {
        let mut config = RovueConfig::default_project(Some("MultipleRules"));
        config.tree = Some(vec![
            TreeRule::mapped("src/First", "game.Workspace.First"),
            TreeRule::mapped("src/Second", "game.ServerStorage.Second"),
        ]);

        assert_eq!(
            SyncEngine::map_path_to_roblox(Path::new("src/First/Thing"), Path::new("src"), &config,),
            "game/Workspace/First/Thing"
        );
        assert_eq!(
            SyncEngine::map_path_to_roblox(
                Path::new("src/Second/Thing"),
                Path::new("src"),
                &config,
            ),
            "game/ServerStorage/Second/Thing"
        );
    }

    #[test]
    fn raw_studio_instance_reference_maps_back_to_workspace_path() {
        let config = RovueConfig::default_project(Some("RawRefs"));
        assert_eq!(
            SyncEngine::instance_reference_to_workspace(
                "Workspace.Vehicle.Chassis",
                Path::new("src"),
                &config,
            ),
            "src/Workspace/Vehicle/Chassis"
        );
    }

    #[test]
    fn imported_root_rule_maps_studio_paths_back_to_disk() {
        let mut config = RovueConfig::default_project(Some("Imported"));
        config.tree = Some(vec![TreeRule::mapped(".", "game")]);

        assert_eq!(
            SyncEngine::map_roblox_to_disk(
                "game.ReplicatedStorage.Shared",
                Path::new("src"),
                &config
            ),
            PathBuf::from("ReplicatedStorage/Shared")
        );

        let default_config = RovueConfig::default_project(Some("Default"));
        assert_eq!(
            SyncEngine::map_roblox_to_disk(
                "game/Workspace/Baseplate",
                Path::new("src"),
                &default_config
            ),
            PathBuf::from("src/Workspace/Baseplate")
        );
    }

    #[test]
    fn process_file_remove_stray_file_returns_none() {
        let temp = tempfile::tempdir().unwrap();
        let watch_dir = temp.path().join("src");
        let instance_dir = watch_dir.join("Thing");
        fs::create_dir_all(&instance_dir).unwrap();
        fs::write(instance_dir.join("meta.yaml"), "ClassName: Part\n").unwrap();
        let stray = instance_dir.join(".DS_Store");
        fs::write(&stray, "hello").unwrap();
        fs::remove_file(&stray).unwrap();

        let config = RovueConfig::default_project(Some("Stray"));
        let engine = SyncEngine::new();
        let payload = engine
            .process_file_remove_with_config(&stray, &watch_dir, &config)
            .unwrap();
        assert!(payload.is_none());
    }

    #[test]
    fn process_file_remove_instance_directory_returns_remove_instance() {
        let temp = tempfile::tempdir().unwrap();
        let watch_dir = temp.path().join("src");
        let instance_dir = watch_dir.join("Thing");
        fs::create_dir_all(&instance_dir).unwrap();
        fs::write(instance_dir.join("meta.yaml"), "ClassName: Part\n").unwrap();
        fs::remove_dir_all(&instance_dir).unwrap();

        let config = RovueConfig::default_project(Some("InstanceDir"));
        let engine = SyncEngine::new();
        let payload = engine
            .process_file_remove_with_config(&instance_dir, &watch_dir, &config)
            .unwrap()
            .expect("removed instance directory should emit a payload");
        assert_eq!(payload.action, SyncAction::RemoveInstance);
        assert_eq!(
            payload.data.get("path").and_then(|v| v.as_str()),
            Some("game/Thing")
        );
    }

    #[test]
    fn process_file_remove_dotted_directory_returns_remove_instance() {
        let temp = tempfile::tempdir().unwrap();
        let watch_dir = temp.path().join("src");
        let instance_dir = watch_dir.join("Map_v1.2");
        fs::create_dir_all(&instance_dir).unwrap();
        fs::write(instance_dir.join("meta.yaml"), "ClassName: Part\n").unwrap();
        fs::remove_dir_all(&instance_dir).unwrap();

        let config = RovueConfig::default_project(Some("DottedDir"));
        let engine = SyncEngine::new();
        let payload = engine
            .process_file_remove_with_config(&instance_dir, &watch_dir, &config)
            .unwrap()
            .expect("removed dotted directory should emit a payload");
        assert_eq!(payload.action, SyncAction::RemoveInstance);
    }

    #[test]
    fn process_file_remove_meta_yaml_returns_none() {
        let temp = tempfile::tempdir().unwrap();
        let watch_dir = temp.path().join("src");
        let instance_dir = watch_dir.join("Thing");
        fs::create_dir_all(&instance_dir).unwrap();
        let meta_path = instance_dir.join("meta.yaml");
        fs::write(&meta_path, "ClassName: Part\n").unwrap();
        fs::remove_file(&meta_path).unwrap();

        let config = RovueConfig::default_project(Some("MetaOnly"));
        let engine = SyncEngine::new();
        let payload = engine
            .process_file_remove_with_config(&meta_path, &watch_dir, &config)
            .unwrap();
        assert!(payload.is_none());
    }
}
