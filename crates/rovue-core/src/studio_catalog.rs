//! The property catalogue Studio's Properties panel actually shows.
//!
//! Rovue used to describe properties from three sources that disagreed: the
//! `rbx_reflection_database` crate (built against Studio 0.728), the mutable
//! API dump fetched by `build.rs`, and a hand-written filter list. Each one was
//! a guess at what Studio does, and the guesses showed: `Position` disappeared
//! even though Studio lists it, `MeshId` appeared even though Studio hides it,
//! and a deprecated lowercase alias could win the day.
//!
//! The panel does not guess. It asks the engine:
//!
//! ```luau
//! ReflectionService:GetPropertiesOfClass(className, {
//!     Security = SecurityCapabilities.new(
//!         -- every capability except RobloxEngine
//!     ),
//! })
//! ```
//!
//! then keeps a row when `Display.DeprecationMessage == nil` and
//! `Permits.Read ~= nil`, applies the deny list from `filterOutProperties`, and
//! sorts by the category ranking in `createGeneralFilter`. Those rules live in
//! the Studio Properties plugin, so this module pins them per Studio build:
//! [`assets/studio-api.json`](../assets/studio-api.json) is a snapshot captured
//! from a live Studio 0.747.0.7471481, and every row carries the panel's own
//! verdict instead of a re-derivation.
//!
//! Layers, in the order they win:
//!
//! 1. `ROVUE_STUDIO_CATALOG` — a snapshot captured from the Studio that is
//!    actually running (`scripts/studio-catalog/` has the generator).
//! 2. `ROVUE_API_DUMP` — a version-pinned `API-Dump.json`, for a machine that
//!    has no snapshot for its Studio build. Rules are re-derived, so the known
//!    engine/dump disagreements (deprecated rows the panel still shows) are
//!    documented here and stay visible through `provenance`.
//! 3. The bundled snapshot — the normal path, independent of the network.
//!
//! The catalogue answers *display* questions only: which rows exist, what
//! section they belong to, whether Studio lets you edit them. It does not
//! replace rbx-dom for value types, defaults, or serialization aliases; those
//! stay in [`crate::reflection`].

use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// The bundled snapshot, captured from a live Studio.
pub const SNAPSHOT: &str = include_str!("../assets/studio-api.json");

/// Section order from `createGeneralFilter`'s `createNextOrder()` table. A
/// category outside this list sorts as `Default` (rank 7) and keeps its own
/// name, exactly like `PROTO_4`/`PROTO_6` in the plugin.
pub const CATEGORY_ORDER: &[&str] = &[
    "Appearance",
    "Data",
    "Transform",
    "Pivot",
    "Behavior",
    "Collision",
    "Part",
    "Default",
    "Tags",
    "Attributes",
];

/// Rows the panel removes even though the engine reports them readable.
///
/// Straight from `filterOutProperties` in `CompiledPackages/Properties`.
pub const DENIED_PROPERTIES: &[(&str, &str)] = &[
    ("BaseScript", "Disabled"),
    ("Instance", "RobloxLocked"),
    ("Instance", "Sandboxed"),
    ("Instance", "SecurityCapabilities"),
    ("Instance", "SourceAssetId"),
    ("Script", "Source"),
    ("GuiObject", "BackgroundColor"),
    ("GuiObject", "BorderColor"),
    ("MeshPart", "MeshId"),
];

const VISIBLE: u32 = 1 << 0;
const WRITABLE: u32 = 1 << 1;
const SERIALIZED: u32 = 1 << 2;
const DEPRECATED: u32 = 1 << 3;
const DENIED: u32 = 1 << 4;

/// Where the active catalogue came from, so a mismatch can be diagnosed instead
/// of guessed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provenance {
    /// A snapshot taken from a live Studio (`ROVUE_STUDIO_CATALOG`).
    Live,
    /// Re-derived from a version-pinned API dump (`ROVUE_API_DUMP`).
    Dump,
    /// The snapshot shipped in the binary.
    Bundled,
}

impl Provenance {
    pub fn as_str(self) -> &'static str {
        match self {
            Provenance::Live => "live",
            Provenance::Dump => "dump",
            Provenance::Bundled => "bundled",
        }
    }
}

/// One row of the panel, with the panel's own verdicts.
///
/// `visible` means "Studio's General tab lists this row": not deprecated,
/// readable under the plugin's security set, and not denied. `writable` is the
/// panel's `not Permits.Write`, i.e. whether the value editor is enabled.
#[derive(Debug, Clone)]
pub struct PropertyRow {
    pub name: String,
    pub owner: String,
    pub category: String,
    pub script_type: String,
    pub engine_type: String,
    pub enum_name: Option<String>,
    pub visible: bool,
    pub writable: bool,
    pub serialized: bool,
    pub deprecated: bool,
    pub denied: bool,
}

impl PropertyRow {
    fn from_flags(
        name: String,
        owner: String,
        category: String,
        script_type: String,
        engine_type: String,
        enum_name: Option<String>,
        flags: u32,
    ) -> Self {
        Self {
            name,
            owner,
            category,
            script_type,
            engine_type,
            enum_name,
            visible: flags & VISIBLE != 0,
            writable: flags & WRITABLE != 0,
            serialized: flags & SERIALIZED != 0,
            deprecated: flags & DEPRECATED != 0,
            denied: flags & DENIED != 0,
        }
    }

    fn from_tuple(value: &Value) -> Option<Self> {
        let items = value.as_array()?;
        Some(Self::from_flags(
            items.first()?.as_str()?.to_string(),
            items.get(1)?.as_str()?.to_string(),
            items.get(2)?.as_str()?.to_string(),
            items.get(3)?.as_str().unwrap_or("").to_string(),
            items.get(4)?.as_str().unwrap_or("").to_string(),
            items.get(5).and_then(Value::as_str).map(str::to_string),
            items.get(6)?.as_u64()? as u32,
        ))
    }
}

/// One class: its superclass, the Studio category the explorer uses, whether
/// `Instance.new` accepts it, and every property row the engine reports.
#[derive(Debug, Clone)]
pub struct ClassEntry {
    pub superclass: Option<String>,
    pub category: Option<String>,
    pub creatable: bool,
    pub rows: Vec<PropertyRow>,
}

/// A whole Studio build's panel catalogue.
#[derive(Debug, Clone)]
pub struct StudioCatalog {
    pub studio_version: String,
    pub provenance: Provenance,
    pub classes: BTreeMap<String, ClassEntry>,
}

/// Index of `Default` in [`CATEGORY_ORDER`]; unknown categories sort there.
const DEFAULT_RANK: usize = 7;

/// The rank a category sorts at; unknown categories share `Default`'s rank.
pub fn category_rank(category: &str) -> usize {
    CATEGORY_ORDER
        .iter()
        .position(|known| *known == category)
        .unwrap_or(DEFAULT_RANK)
}

/// Whether the panel removes this `(owner, property)` pair.
pub fn is_denied(owner: &str, name: &str) -> bool {
    DENIED_PROPERTIES
        .iter()
        .any(|(denied_owner, denied_name)| *denied_owner == owner && *denied_name == name)
}

/// The panel's row comparator: category rank, then category name, then
/// property name.
///
/// The category name only breaks ties between categories that share a rank
/// (every unknown category sorts at `Default`'s rank), but it matters: without
/// it, rows from `Debugging` and `Text` interleave under rank 7 even though
/// the panel draws them as separate, alphabetically ordered sections.
pub fn sort_rows(rows: &mut [&PropertyRow]) {
    rows.sort_by(|a, b| {
        category_rank(&a.category)
            .cmp(&category_rank(&b.category))
            .then_with(|| a.category.cmp(&b.category))
            .then_with(|| a.name.cmp(&b.name))
    });
}

static BUNDLED: OnceLock<StudioCatalog> = OnceLock::new();
static ACTIVE: OnceLock<StudioCatalog> = OnceLock::new();

impl StudioCatalog {
    /// The catalogue shipped with this binary.
    pub fn bundled() -> &'static StudioCatalog {
        BUNDLED.get_or_init(|| {
            StudioCatalog::from_snapshot(SNAPSHOT, Provenance::Bundled)
                .expect("the bundled Studio catalogue is valid JSON")
        })
    }

    /// The catalogue every consumer should use.
    ///
    /// Reads `ROVUE_STUDIO_CATALOG` and `ROVUE_API_DUMP` once per process; a
    /// malformed override falls back to the bundled snapshot rather than
    /// failing, because a property panel that cannot load is worse than one
    /// pinned to the bundled build.
    pub fn active() -> &'static StudioCatalog {
        ACTIVE.get_or_init(|| {
            if let Ok(path) = std::env::var("ROVUE_STUDIO_CATALOG") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    if let Ok(catalog) = StudioCatalog::from_snapshot(&text, Provenance::Live) {
                        return catalog;
                    }
                }
            }
            if let Ok(path) = std::env::var("ROVUE_API_DUMP") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    if let Ok(mut catalog) = StudioCatalog::from_api_dump(&text) {
                        catalog.merge_missing(StudioCatalog::bundled());
                        return catalog;
                    }
                }
            }
            StudioCatalog::bundled().clone()
        })
    }

    /// Parse a snapshot in the shape [`SNAPSHOT`] uses.
    pub fn from_snapshot(text: &str, provenance: Provenance) -> serde_json::Result<Self> {
        let value: Value = serde_json::from_str(text)?;
        let studio_version = value
            .get("studioVersion")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let mut classes = BTreeMap::new();
        if let Some(map) = value.get("classes").and_then(Value::as_object) {
            for (name, entry) in map {
                let superclass = entry
                    .get("superclass")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let category = entry
                    .get("category")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let creatable = entry
                    .get("creatable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let rows = entry
                    .get("rows")
                    .and_then(Value::as_array)
                    .map(|rows| rows.iter().filter_map(PropertyRow::from_tuple).collect())
                    .unwrap_or_default();
                classes.insert(
                    name.clone(),
                    ClassEntry {
                        superclass,
                        category,
                        creatable,
                        rows,
                    },
                );
            }
        }
        Ok(Self {
            studio_version,
            provenance,
            classes,
        })
    }

    /// Re-derive a catalogue from `API-Dump.json`.
    ///
    /// This is the no-snapshot fallback. The dump is a *declaration* file: it
    /// carries security levels and tags, not the panel's verdicts, so the rules
    /// are rebuilt here. Two divergences are known and accepted, because the
    /// panel removes a row only when the engine sets a deprecation message:
    /// the dump flags `TextLabel.TextColor` as `Deprecated` while Studio still
    /// shows it, and the dump omits engine-only properties (`UniqueId`,
    /// `Folder.ExplorerIconContent`). Callers should merge the bundled
    /// snapshot over the result; [`StudioCatalog::active`] does.
    pub fn from_api_dump(text: &str) -> serde_json::Result<Self> {
        let value: Value = serde_json::from_str(text)?;
        let Some(dump_classes) = value.get("Classes").and_then(Value::as_array) else {
            return Ok(Self {
                studio_version: "unknown".to_string(),
                provenance: Provenance::Dump,
                classes: BTreeMap::new(),
            });
        };

        let mut raw: BTreeMap<&str, &Value> = BTreeMap::new();
        for class in dump_classes {
            if let Some(name) = class.get("Name").and_then(Value::as_str) {
                raw.insert(name, class);
            }
        }

        let mut classes = BTreeMap::new();
        for (name, class) in &raw {
            let superclass = class
                .get("Superclass")
                .and_then(Value::as_str)
                .map(str::to_string);
            let rows = effective_rows(name, &raw);
            classes.insert(
                (*name).to_string(),
                ClassEntry {
                    superclass,
                    category: None,
                    creatable: is_creatable_dump_class(class),
                    rows,
                },
            );
        }

        Ok(Self {
            studio_version: value
                .get("Version")
                .map(|version| version.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            provenance: Provenance::Dump,
            classes,
        })
    }

    /// Fill classes and rows the dump does not know from a snapshot.
    ///
    /// The engine reports properties the public dump omits (`UniqueId`,
    /// `ExplorerIconContent`, the internal `*Replicate` spellings). Dropping
    /// them would make the panel *less* right than the bundled snapshot, so
    /// rows already decided by the dump win and everything else is kept.
    pub fn merge_missing(&mut self, fallback: &StudioCatalog) {
        for (class_name, fallback_entry) in &fallback.classes {
            match self.classes.get_mut(class_name) {
                Some(entry) => {
                    let known: std::collections::HashSet<String> =
                        entry.rows.iter().map(|row| row.name.clone()).collect();
                    for row in &fallback_entry.rows {
                        if !known.contains(&row.name) {
                            entry.rows.push(row.clone());
                        }
                    }
                    if entry.category.is_none() {
                        entry.category = fallback_entry.category.clone();
                    }
                    if entry.superclass.is_none() {
                        entry.superclass = fallback_entry.superclass.clone();
                    }
                    entry.creatable |= fallback_entry.creatable;
                }
                None => {
                    self.classes
                        .insert(class_name.clone(), fallback_entry.clone());
                }
            }
        }
    }

    pub fn class(&self, class_name: &str) -> Option<&ClassEntry> {
        self.classes.get(class_name)
    }

    /// Every effective row for a class, most-derived declaration winning.
    ///
    /// Snapshot classes already store the engine's effective list; a class the
    /// catalogue does not know (a Studio build newer than the dump, or a typo)
    /// is assembled from its ancestors so completion still works.
    pub fn rows_for(&self, class_name: &str) -> Vec<&PropertyRow> {
        if let Some(entry) = self.classes.get(class_name) {
            return entry.rows.iter().collect();
        }
        let mut rows: Vec<&PropertyRow> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut current = Some(class_name);
        while let Some(name) = current {
            let Some(entry) = self.classes.get(name) else {
                break;
            };
            for row in &entry.rows {
                if seen.insert(row.name.as_str()) {
                    rows.push(row);
                }
            }
            current = entry.superclass.as_deref();
        }
        rows
    }

    pub fn row(&self, class_name: &str, property_name: &str) -> Option<&PropertyRow> {
        self.rows_for(class_name)
            .into_iter()
            .find(|row| row.name == property_name)
    }

    /// The rows Studio's General tab lists, in Studio's order: category rank,
    /// then category name, then property name (the panel's comparator is
    /// case-sensitive).
    pub fn visible_rows(&self, class_name: &str) -> Vec<&PropertyRow> {
        let mut rows: Vec<&PropertyRow> = self
            .rows_for(class_name)
            .into_iter()
            .filter(|row| row.visible)
            .collect();
        sort_rows(&mut rows);
        rows
    }

    /// Every property name the engine reports for a class, visible or not.
    pub fn property_names(&self, class_name: &str) -> Vec<String> {
        self.rows_for(class_name)
            .into_iter()
            .map(|row| row.name.clone())
            .collect()
    }

    pub fn creatable_classes(&self) -> Vec<String> {
        self.classes
            .iter()
            .filter(|(_, entry)| entry.creatable)
            .map(|(name, _)| name.clone())
            .collect()
    }
}

/// `Instance.new` is the only honest test of creatability, and the snapshot
/// records it. A dump does not, so approximate with the tags it does carry.
fn is_creatable_dump_class(class: &Value) -> bool {
    let tags: Vec<&str> = class
        .get("Tags")
        .and_then(Value::as_array)
        .map(|tags| tags.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    !tags
        .iter()
        .any(|tag| matches!(*tag, "NotCreatable" | "Service" | "Deprecated"))
}

/// Effective property rows for one class, from a dump: walk the superclass
/// chain and keep the most-derived declaration of each name.
fn effective_rows(class_name: &str, raw: &BTreeMap<&str, &Value>) -> Vec<PropertyRow> {
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut current = Some(class_name);
    while let Some(name) = current {
        let Some(class) = raw.get(name) else {
            break;
        };
        if let Some(members) = class.get("Members").and_then(Value::as_array) {
            for member in members {
                if member.get("MemberType").and_then(Value::as_str) != Some("Property") {
                    continue;
                }
                let Some(property_name) = member.get("Name").and_then(Value::as_str) else {
                    continue;
                };
                if !seen.insert(property_name.to_string()) {
                    continue;
                }
                rows.push(dump_row(name, property_name, member));
            }
        }
        current = class.get("Superclass").and_then(Value::as_str);
    }
    rows
}

fn dump_row(owner: &str, name: &str, member: &Value) -> PropertyRow {
    let tags: Vec<&str> = member
        .get("Tags")
        .and_then(Value::as_array)
        .map(|tags| tags.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let read = member
        .pointer("/Security/Read")
        .and_then(Value::as_str)
        .unwrap_or("None");
    let write = member
        .pointer("/Security/Write")
        .and_then(Value::as_str)
        .unwrap_or("None");
    let value_type = member.get("ValueType");
    let type_name = value_type
        .and_then(|value| value.get("Name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let type_category = value_type
        .and_then(|value| value.get("Category"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let enum_name = (type_category == "Enum").then(|| type_name.to_string());

    let blocked = |level: &str| matches!(level, "RobloxSecurity" | "RobloxEngineSecurity");
    let deprecated = tags.contains(&"Deprecated");
    let denied = is_denied(owner, name);
    let readable = !blocked(read) && !tags.contains(&"NotScriptable");
    let writable = !blocked(write)
        && write != "NotAccessibleSecurity"
        && !tags.contains(&"ReadOnly")
        && !tags.contains(&"NotScriptable");

    let mut flags = 0;
    if readable && !deprecated && !denied {
        flags |= VISIBLE;
    }
    if writable {
        flags |= WRITABLE;
    }
    if member
        .pointer("/Serialization/CanSave")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        flags |= SERIALIZED;
    }
    if deprecated {
        flags |= DEPRECATED;
    }
    if denied {
        flags |= DENIED;
    }

    PropertyRow {
        name: name.to_string(),
        owner: owner.to_string(),
        category: member
            .get("Category")
            .and_then(Value::as_str)
            .unwrap_or("Default")
            .to_string(),
        // The dump names engine types, not script types; `Enum` is enough for
        // the editor, and rbx-dom still owns the real value type.
        script_type: match type_category {
            "Enum" => "EnumItem".to_string(),
            "Primitive" => primitive_script_type(type_name).to_string(),
            _ => type_name.to_string(),
        },
        engine_type: type_name.to_string(),
        enum_name,
        visible: flags & VISIBLE != 0,
        writable: flags & WRITABLE != 0,
        serialized: flags & SERIALIZED != 0,
        deprecated: flags & DEPRECATED != 0,
        denied: flags & DENIED != 0,
    }
}

fn primitive_script_type(name: &str) -> &str {
    match name {
        "bool" => "boolean",
        "float" | "double" | "int" | "int64" => "number",
        "string" => "string",
        "RefType" => "Instance",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_snapshot_loads_and_covers_studio_classes() {
        let catalog = StudioCatalog::bundled();
        assert!(catalog.classes.len() > 500, "snapshot should be complete");
        let part = catalog.class("Part").expect("Part");
        assert_eq!(part.superclass.as_deref(), Some("FormFactorPart"));
        assert!(part.creatable);
        assert!(!catalog.class("Workspace").expect("Workspace").creatable);
    }

    #[test]
    fn general_tab_rows_match_studio_rules() {
        let catalog = StudioCatalog::bundled();
        let names: Vec<&str> = catalog
            .visible_rows("Part")
            .iter()
            .map(|row| row.name.as_str())
            .collect();

        // Studio shows these in the General tab even though the API dump calls
        // `Position` and `Orientation` hidden: they are readable, not deprecated.
        assert!(names.contains(&"Position"));
        assert!(names.contains(&"Orientation"));
        // ... and hides these, which are not readable or are denied outright.
        assert!(!names.contains(&"size"));
        assert!(!names.contains(&"archivable"));
        // `Hidden` in the dump is not `hidden` in Studio.
        assert!(names.contains(&"LocalTransparencyModifier"));
    }

    #[test]
    fn mesh_id_is_denied_even_though_it_is_readable() {
        let catalog = StudioCatalog::bundled();
        assert!(is_denied("MeshPart", "MeshId"));
        let rows: Vec<&str> = catalog
            .visible_rows("MeshPart")
            .iter()
            .map(|row| row.name.as_str())
            .collect();
        assert!(!rows.contains(&"MeshId"));
        assert!(rows.contains(&"MeshContent"));
    }

    #[test]
    fn script_source_and_disabled_are_denied() {
        let catalog = StudioCatalog::bundled();
        let rows: Vec<&str> = catalog
            .visible_rows("Script")
            .iter()
            .map(|row| row.name.as_str())
            .collect();
        assert!(!rows.contains(&"Source"));
        assert!(!rows.contains(&"Disabled"));
        assert!(rows.contains(&"Enabled"));
        assert!(!catalog.row("Script", "ClassName").unwrap().writable);
    }

    #[test]
    fn rows_are_sorted_by_category_rank_then_name() {
        let catalog = StudioCatalog::bundled();
        let rows = catalog.visible_rows("Part");
        let mut previous: Option<(usize, &str, &str)> = None;
        for row in rows {
            let rank = category_rank(&row.category);
            if let Some((previous_rank, previous_category, previous_name)) = previous {
                assert!(
                    previous_rank < rank
                        || (previous_rank == rank
                            && (previous_category < row.category.as_str()
                                || (previous_category == row.category.as_str()
                                    && previous_name <= row.name.as_str()))),
                    "{}::{} is out of order",
                    row.category,
                    row.name
                );
            }
            previous = Some((rank, row.category.as_str(), row.name.as_str()));
        }
    }

    #[test]
    fn unknown_categories_sort_with_default() {
        assert_eq!(CATEGORY_ORDER[DEFAULT_RANK], "Default");
        assert_eq!(category_rank("Appearance"), 0);
        assert_eq!(category_rank("Attributes"), 9);
        assert_eq!(category_rank("Made Up"), category_rank("Default"));
    }
}
