//! Values a fresh instance holds, captured from the engine once and reused.
//!
//! Roblox publishes no machine-readable default for a property: the public API
//! dump carries `Default` only on *function parameters*, `ReflectionMetadata.xml`
//! and `content/api_docs/*.json` in the Studio install carry none at all, and the
//! bundled reflection database describes 1 774 of 3 936 properties. Everything
//! else used to be guessed, and the guesses were wrong exactly where they showed:
//! `Script.Enabled` came out `false` instead of `true`, `Humanoid.Health` `0`
//! instead of `100`, `Part.BrickColor` an empty string that is not a colour.
//!
//! So the answer is a *capture*: something that can see a real instance writes
//! what it saw, and every later run — including runs with Studio closed — reads
//! it back. The file is deliberately plain JSON with a version stamp, because a
//! default belongs to an engine build:
//!
//! ```json
//! {
//!   "studioVersion": "version-d0e8cfcd943d4ae2",
//!   "source": "rovue-plugin",
//!   "classes": { "Script": { "Enabled": true }, "Part": { "BrickColor": 194 } }
//! }
//! ```
//!
//! Producers are interchangeable, which is the point: the Studio plugin fills it
//! by creating one throwaway instance per class, a captured file can be committed
//! to the project or shared between machines, and a project can correct a value
//! by hand. Consumers never learn where a value came from — they only gain the
//! right to shorten a sync, and a value nobody captured stays unknown (never
//! invented), which keeps "unknown" the safe answer rather than the common one.
//!
//! Lookup order: `ROVUE_DEFAULTS` (an explicit path, used by tests and CI), then
//! `defaults.json` next to the nearest `rovue.yaml` above the working directory.

use crate::Result;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

pub const FILE_NAME: &str = "defaults.json";
const ENV_PATH: &str = "ROVUE_DEFAULTS";

/// Captured defaults, keyed by class then property, in the same JSON shape the
/// sync payloads use so a comparison never crosses two representations.
#[derive(Debug, Clone, Default)]
pub struct DefaultRegistry {
    studio_version: Option<String>,
    source: Option<String>,
    classes: BTreeMap<String, BTreeMap<String, Value>>,
}

impl DefaultRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_origin(studio_version: Option<String>, source: Option<String>) -> Self {
        Self {
            studio_version,
            source,
            classes: BTreeMap::new(),
        }
    }

    pub fn studio_version(&self) -> Option<&str> {
        self.studio_version.as_deref()
    }

    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    /// Records one captured value. The last write wins: a later capture comes
    /// from a newer engine, and mixing two engines silently is worse than
    /// keeping the newest observation.
    pub fn insert(&mut self, class: &str, property: &str, value: Value) {
        self.classes
            .entry(class.to_string())
            .or_default()
            .insert(property.to_string(), value);
    }

    pub fn get(&self, class: &str, property: &str) -> Option<&Value> {
        self.classes
            .get(class)
            .and_then(|props| props.get(property))
    }

    pub fn knows_class(&self, class: &str) -> bool {
        self.classes.contains_key(class)
    }

    /// Every captured pair, keyed by class then property.
    ///
    /// A capture is keyed by the class the engine instantiated, while a
    /// reflection database declares a property on the class that introduced it.
    /// A consumer that knows about the class hierarchy needs the raw pairs to
    /// line the two up; nobody else should have to.
    pub fn classes(&self) -> &BTreeMap<String, BTreeMap<String, Value>> {
        &self.classes
    }

    pub fn class_count(&self) -> usize {
        self.classes.len()
    }

    pub fn property_count(&self) -> usize {
        self.classes.values().map(BTreeMap::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    /// Replaces whole classes from another capture, keeping the origin of the
    /// incoming one: a capture is a snapshot of an engine, not a merge of two.
    pub fn merge_from(&mut self, other: &DefaultRegistry) {
        for (class, props) in &other.classes {
            self.classes.insert(class.clone(), props.clone());
        }
        if other.studio_version.is_some() {
            self.studio_version = other.studio_version.clone();
        }
        if other.source.is_some() {
            self.source = other.source.clone();
        }
    }

    pub fn from_json(value: &Value) -> Self {
        let mut registry = DefaultRegistry {
            studio_version: value
                .get("studioVersion")
                .and_then(Value::as_str)
                .map(str::to_string),
            source: value
                .get("source")
                .and_then(Value::as_str)
                .map(str::to_string),
            classes: BTreeMap::new(),
        };

        if let Some(classes) = value.get("classes").and_then(Value::as_object) {
            for (class, props) in classes {
                let Some(props) = props.as_object() else {
                    continue;
                };
                for (property, captured) in props {
                    registry.insert(class, property, captured.clone());
                }
            }
        }

        registry
    }

    pub fn to_json(&self) -> Value {
        let mut classes = Map::new();
        for (class, props) in &self.classes {
            let mut entry = Map::new();
            for (property, value) in props {
                entry.insert(property.clone(), value.clone());
            }
            classes.insert(class.clone(), Value::Object(entry));
        }

        let mut root = Map::new();
        root.insert(
            "studioVersion".to_string(),
            self.studio_version
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        root.insert(
            "source".to_string(),
            self.source
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        root.insert("classes".to_string(), Value::Object(classes));
        Value::Object(root)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let value: Value = serde_json::from_str(&text)?;
        Ok(Self::from_json(&value))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(&self.to_json())?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(path, format!("{text}\n"))?;
        Ok(())
    }
}

/// `defaults.json` beside the nearest `rovue.yaml` at or above `start`.
pub fn find_project_registry(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start);
    while let Some(directory) = current {
        let candidate = directory.join(FILE_NAME);
        if candidate.is_file() {
            return Some(candidate);
        }
        current = directory.parent();
    }
    None
}

/// The project root: the nearest directory holding `rovue.yaml` at or above
/// `start`.
///
/// The server knows this directory already; the CLI does not, and an explicit
/// `--import` has to land in the project the user is standing in rather than in
/// a nested folder that happens to be the working directory.
pub fn find_project_root(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start);
    while let Some(directory) = current {
        if directory.join("rovue.yaml").is_file() {
            return Some(directory.to_path_buf());
        }
        current = directory.parent();
    }
    None
}

/// Where the capture of one project lives. Deliberately anchored on the project
/// directory instead of walked up from, because a capture belongs to *this*
/// project's engine build, not to whichever parent happens to have one.
pub fn project_capture_path(project_dir: &Path) -> PathBuf {
    project_dir.join(FILE_NAME)
}

/// Whether this project already has a capture, so neither the server asks for
/// one again on every reconnect nor a caller has to `stat` the path itself.
pub fn project_capture_exists(project_dir: &Path) -> bool {
    project_capture_path(project_dir).is_file()
}

/// The 2nd component of a `generation.version.patch.commit` engine version
/// (`"0.741.19.7411056"` -> `741`), or `None` when the string carries no such
/// generation (`"unknown"`, `"test-engine"`, `"version-d0e8..."`).
///
/// Roblox's own reflection database stores the same shape as `[u32; 4]`
/// (`[0, 741, 19, 7411056]`), so the two can be compared without knowing which
/// spelling the other side used.
pub fn generation_component(version: &str) -> Option<u32> {
    version.split('.').nth(1)?.trim().parse::<u32>().ok()
}

/// What the session may assume about an existing capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTrust {
    /// There is no capture at all; nothing to trust or distrust.
    NoCapture,
    /// The capture may shorten a payload: it belongs to this engine generation,
    /// or the engine did not say a version and the documented choice is to keep
    /// trusting what the project already holds.
    Trusted,
    /// The capture belongs to a different engine generation (or is not a
    /// version at all while the engine is). It must behave like no capture:
    /// never omit a value against it, and ask for a fresh one.
    Untrusted,
}

/// Decides whether a capture may act as this session's oracle.
///
/// Only the engine generation (the second version component) is compared:
/// patch and commit move without changing what a fresh instance holds, while a
/// different generation is a different Roblox release and therefore a different
/// set of defaults. A live engine that reports nothing parseable keeps the
/// capture trusted, because an older plugin that sends no version must not lose
/// the project's defaults; a capture that cannot be parsed while the engine is
/// known does *not* get that benefit.
pub fn capture_trust(live_version: Option<&str>, capture_version: Option<&str>) -> CaptureTrust {
    let Some(capture_version) = capture_version else {
        return CaptureTrust::NoCapture;
    };
    let Some(live_version) = live_version else {
        return CaptureTrust::Trusted;
    };
    let Some(live_generation) = generation_component(live_version) else {
        return CaptureTrust::Trusted;
    };
    match generation_component(capture_version) {
        Some(captured_generation) if captured_generation == live_generation => {
            CaptureTrust::Trusted
        }
        _ => CaptureTrust::Untrusted,
    }
}

/// Process-wide capture plus whether the session may use it as an oracle.
///
/// A run cannot change the engine it was started against, but a long-lived
/// `rovue serve` can: the plugin answers a `DefaultsRequest` while the server
/// runs, and a later reconnect can present a different Studio. The state is
/// therefore mutable (`RwLock`) instead of a `OnceLock` of the first value, and
/// `trusted` records whether the current capture matches the connected engine.
struct ActiveSlot {
    /// `None` until the first load; the loaded value itself may be `None`.
    registry: Option<&'static DefaultRegistry>,
    loaded: bool,
    trusted: bool,
}

static ACTIVE: OnceLock<RwLock<ActiveSlot>> = OnceLock::new();

fn slot() -> &'static RwLock<ActiveSlot> {
    ACTIVE.get_or_init(|| {
        RwLock::new(ActiveSlot {
            registry: None,
            loaded: false,
            trusted: false,
        })
    })
}

/// An explicit `ROVUE_DEFAULTS` path wins, then the project file. An empty
/// capture is not a source of truth, so it loads as `None`.
fn load_configured() -> Option<DefaultRegistry> {
    if let Ok(path) = std::env::var(ENV_PATH) {
        if !path.is_empty() {
            return DefaultRegistry::load(Path::new(&path)).ok();
        }
    }
    let start = std::env::current_dir().ok()?;
    let path = find_project_registry(&start)?;
    let registry = DefaultRegistry::load(&path).ok()?;
    if registry.is_empty() {
        return None;
    }
    Some(registry)
}

fn ensure_loaded(active: &mut ActiveSlot) {
    if active.loaded {
        return;
    }
    active.loaded = true;
    // A capture loaded from disk or the environment has no engine to disagree
    // with it yet, so it starts trusted; a later `CLIENT_HELLO` may downgrade it.
    let loaded = load_configured();
    active.trusted = loaded.is_some();
    active.registry = loaded.map(|registry| &*Box::leak(Box::new(registry)));
}

/// The registry every consumer reads, regardless of trust. Reporting commands
/// (`rovue defaults`) use this so a stale capture is still shown for what it is.
pub fn active() -> Option<&'static DefaultRegistry> {
    let mut guard = slot().write().expect("defaults registry lock poisoned");
    ensure_loaded(&mut guard);
    guard.registry
}

/// The registry a session may actually omit values against: `None` while the
/// capture is untrusted, so an untrusted capture behaves exactly like no
/// capture (`defaultKnown` stays false, nothing is omitted).
pub fn trusted() -> Option<&'static DefaultRegistry> {
    let mut guard = slot().write().expect("defaults registry lock poisoned");
    ensure_loaded(&mut guard);
    if guard.trusted {
        guard.registry
    } else {
        None
    }
}

/// Marks the loaded capture trusted or untrusted for this process. A mismatch
/// between the engine and the capture calls this with `false`; a matching engine
/// calls it with `true`.
pub fn set_trusted(trusted: bool) {
    let mut guard = slot().write().expect("defaults registry lock poisoned");
    ensure_loaded(&mut guard);
    guard.trusted = trusted;
}

/// Hot-swaps in a capture written by the connected engine, and trusts it.
///
/// Called after a successful `DefaultsCapture` write: the answer came from the
/// Studio that is connected right now, so it is this engine's word even if the
/// project held nothing (or something stale) before. The old registry is left
/// leaked, which is deliberate: `active()` hands out `&'static` references and a
/// server swaps at most a handful of times in its life.
pub fn install(registry: DefaultRegistry) {
    let leaked: &'static DefaultRegistry = Box::leak(Box::new(registry));
    let mut guard = slot().write().expect("defaults registry lock poisoned");
    guard.loaded = true;
    guard.registry = Some(leaked);
    guard.trusted = true;
}

/// Captured value for one property, if any producer has ever reported it and
/// the capture is trusted by this session.
pub fn lookup(class_name: &str, property_name: &str) -> Option<Value> {
    trusted()?.get(class_name, property_name).cloned()
}

/// Coverage of one capture against the classes of interest, for reporting.
pub fn coverage(registry: &DefaultRegistry, classes: &[String]) -> Value {
    let known = classes
        .iter()
        .filter(|class| registry.knows_class(class))
        .count();
    json!({
        "studioVersion": registry.studio_version().unwrap_or("unknown"),
        "source": registry.source().unwrap_or("unknown"),
        "classes": registry.class_count(),
        "properties": registry.property_count(),
        "requestedClasses": classes.len(),
        "capturedClasses": known,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> DefaultRegistry {
        let mut registry = DefaultRegistry::with_origin(
            Some("version-test".to_string()),
            Some("unit-test".to_string()),
        );
        registry.insert("Script", "Enabled", Value::Bool(true));
        registry.insert("Humanoid", "Health", json!(100.0));
        registry
    }

    #[test]
    fn a_capture_round_trips_through_json() {
        let registry = sample();
        let restored = DefaultRegistry::from_json(&registry.to_json());
        assert_eq!(restored.studio_version(), Some("version-test"));
        assert_eq!(restored.source(), Some("unit-test"));
        assert_eq!(restored.get("Script", "Enabled"), Some(&Value::Bool(true)));
        assert_eq!(restored.get("Humanoid", "Health"), Some(&json!(100.0)));
        assert_eq!(restored.get("Script", "Source"), None);
        assert_eq!(restored.property_count(), 2);
    }

    #[test]
    fn a_capture_survives_a_file_round_trip() {
        let root = std::env::temp_dir().join("rovue-defaults-test");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("temp dir");
        let path = root.join(FILE_NAME);

        sample().save(&path).expect("save");
        let loaded = DefaultRegistry::load(&path).expect("load");
        assert_eq!(loaded.class_count(), 2);
        assert_eq!(loaded.get("Script", "Enabled"), Some(&Value::Bool(true)));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_project_file_is_found_from_a_subdirectory() {
        let root = std::env::temp_dir().join("rovue-defaults-walk");
        let nested = root.join("src").join("Workspace");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&nested).expect("temp dirs");
        std::fs::write(root.join("rovue.yaml"), "name: Walk\n").expect("config");
        sample().save(&root.join(FILE_NAME)).expect("save");

        let found = find_project_registry(&nested).expect("found");
        assert_eq!(found, root.join(FILE_NAME));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_project_root_is_found_from_a_subdirectory() {
        let root = std::env::temp_dir().join("rovue-defaults-root");
        let nested = root.join("src").join("Workspace");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&nested).expect("temp dirs");
        std::fs::write(root.join("rovue.yaml"), "name: Root\n").expect("config");

        assert_eq!(find_project_root(&nested), Some(root.clone()));
        // A project without a capture yet says so, instead of answering with an
        // empty registry that would look like a captured engine.
        assert!(!project_capture_exists(&root));
        assert_eq!(project_capture_path(&root), root.join(FILE_NAME));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_empty_capture_is_not_a_source_of_truth() {
        // Nothing captured must be indistinguishable from no file at all, so a
        // stale scaffold cannot silently pin every default to "unknown".
        let empty = DefaultRegistry::from_json(&json!({ "classes": {} }));
        assert!(empty.is_empty());
        assert_eq!(empty.get("Script", "Enabled"), None);
    }

    #[test]
    fn engine_generation_is_the_second_component() {
        assert_eq!(generation_component("0.741.19.7411056"), Some(741));
        assert_eq!(generation_component("0.741"), Some(741));
        assert_eq!(generation_component("unknown"), None);
        assert_eq!(generation_component("test-engine"), None);
        assert_eq!(generation_component("version-d0e8cfcd943d4ae2"), None);
    }

    #[test]
    fn capture_trust_follows_the_version_policy() {
        // No capture: nothing to trust.
        assert_eq!(
            capture_trust(Some("0.741.19.7411056"), None),
            CaptureTrust::NoCapture
        );
        // Same generation: the capture describes this engine.
        assert_eq!(
            capture_trust(Some("0.741.19.7411056"), Some("0.741.1.100")),
            CaptureTrust::Trusted
        );
        // Different generation: a different Roblox release, a different answer.
        assert_eq!(
            capture_trust(Some("0.741.19.7411056"), Some("0.700.1.100")),
            CaptureTrust::Untrusted
        );
        // Capture is not a version at all while the engine is known.
        assert_eq!(
            capture_trust(Some("0.741.19.7411056"), Some("test-engine")),
            CaptureTrust::Untrusted
        );
        // The engine did not say a parseable version: keep what the project has.
        assert_eq!(
            capture_trust(Some("unknown"), Some("0.700.1.100")),
            CaptureTrust::Trusted
        );
        assert_eq!(
            capture_trust(None, Some("0.700.1.100")),
            CaptureTrust::Trusted
        );
    }
}
