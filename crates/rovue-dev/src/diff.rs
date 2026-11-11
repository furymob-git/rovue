//! Compares a Studio-resaved defaults place against a captured `defaults.json`.
//!
//! The place is decoded with rbx_xml using [`rbx_xml::DecodeOptions::new`]
//! (`IgnoreUnknown` plus the bundled reflection database — the same approach
//! `rbx_reflector` takes), the tree is walked breadth-first, and each class is
//! statically deduplicated (a `Camera` appears under every model, so only the
//! first instance of a class is read). For every serialized property the value
//! is converted to the capture's JSON shape and compared.
//!
//! The important output is a **divergence**: Studio serialized a property
//! whose value is exactly what our capture records for it. We would omit that
//! property from a sync because it looks like a default, while Studio insists
//! on writing it — so the property belongs in the protected list. The report
//! also lists the context (where the reflection database and the capture
//! disagree) and the skipped/uncomparable statistics.

use crate::convert::{
    debug_to_json, enum_name_for, uncomparable_kind, values_equal, variant_to_json,
};
use rbx_dom_weak::types::{Ref, Variant};
use rbx_reflection::ReflectionDatabase;
use rovue_core::defaults::{self, DefaultRegistry};
use rovue_core::reflection::ReflectionEngine;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;

/// Default output directory, relative to the workspace root.
pub const DEFAULT_OUT_DIR: &str = "target/defaults-harness";

const JSON_REPORT: &str = "diff-report.json";
const MARKDOWN_REPORT: &str = "diff-report.md";

/// Inputs for one diff run.
#[derive(Debug, Clone)]
pub struct DiffOptions {
    /// The place Studio resaved.
    pub saved: PathBuf,
    /// Explicit capture path. When `None`, a `defaults.json` beside the nearest
    /// project file above `capture_search_start` is used.
    pub capture: Option<PathBuf>,
    /// Where the upward search for `defaults.json` begins when `capture` is
    /// `None`. Kept explicit so a test never depends on the process directory.
    pub capture_search_start: PathBuf,
    /// Directory the Markdown and JSON reports are written to.
    pub out_dir: PathBuf,
}

/// A property Studio serialized whose value matches the capture.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Divergence {
    pub class: String,
    pub property: String,
    pub value: Value,
    /// Whether the property is already in the protected list.
    pub already_protected: bool,
    /// Whether the property is one the omission path never treats as a default
    /// (`Source`, `Name`, `Parent`, `ClassName`).
    pub never_treated_as_default: bool,
}

/// A property where the reflection database and the capture disagree.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbCaptureConflict {
    pub class: String,
    pub property: String,
    pub database_value: Value,
    pub captured_value: Value,
}

/// A serialized property whose type is not comparable with a capture.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UncomparableValue {
    pub class: String,
    pub property: String,
    pub kind: String,
}

/// The full result of a diff run, also written to disk as JSON.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffReport {
    pub saved: String,
    pub capture: Option<String>,
    pub capture_missing: bool,
    pub studio_version: Option<String>,
    pub classes_instantiated: usize,
    pub properties_seen: usize,
    pub divergences: Vec<Divergence>,
    pub db_capture_conflicts: Vec<DbCaptureConflict>,
    pub requested_classes: usize,
    pub classes_not_instantiated: Vec<String>,
    pub uncomparable_values: Vec<UncomparableValue>,
}

/// One decoded, comparable property of a first-seen class.
struct Observed {
    class: String,
    property: String,
    value: Value,
}

/// Runs the comparison and writes both reports into `options.out_dir`.
pub fn run(options: &DiffOptions) -> anyhow::Result<DiffReport> {
    let db = rbx_reflection_database::get()
        .map_err(|error| anyhow::anyhow!("reflection database unavailable: {error}"))?;

    let file = std::fs::File::open(&options.saved).map_err(|error| {
        anyhow::anyhow!(
            "cannot open saved place '{}': {error}",
            options.saved.display()
        )
    })?;
    let dom = rbx_xml::from_reader(file, rbx_xml::DecodeOptions::new()).map_err(|error| {
        anyhow::anyhow!(
            "cannot decode saved place '{}': {error}",
            options.saved.display()
        )
    })?;

    let mut seen_classes: BTreeSet<String> = BTreeSet::new();
    let mut instantiated: BTreeSet<String> = BTreeSet::new();
    let mut observed: Vec<Observed> = Vec::new();
    let mut uncomparable: Vec<UncomparableValue> = Vec::new();

    let mut queue: VecDeque<Ref> = dom.root().children().iter().copied().collect();
    while let Some(referent) = queue.pop_front() {
        let Some(instance) = dom.get_by_ref(referent) else {
            continue;
        };
        let class = instance.class.clone();
        instantiated.insert(class.clone());
        if seen_classes.insert(class.clone()) {
            let mut properties: Vec<(&String, &Variant)> = instance.properties.iter().collect();
            properties.sort_by(|left, right| left.0.cmp(right.0));
            for (property, variant) in properties {
                let enum_name = enum_name_for(db, &class, property);
                match variant_to_json(variant, enum_name.as_deref()) {
                    Some(value) => observed.push(Observed {
                        class: class.clone(),
                        property: property.clone(),
                        value,
                    }),
                    None => uncomparable.push(UncomparableValue {
                        class: class.clone(),
                        property: property.clone(),
                        kind: uncomparable_kind(variant).unwrap_or("Unknown").to_string(),
                    }),
                }
            }
        }
        queue.extend(instance.children().iter().copied());
    }

    let (capture, capture_path) = load_capture(options)?;
    let capture_missing = capture.is_none();

    let mut divergences: Vec<Divergence> = Vec::new();
    if let Some(registry) = &capture {
        for observation in &observed {
            let Some(captured) =
                capture_lookup(db, registry, &observation.class, &observation.property)
            else {
                continue;
            };
            if !values_equal(&observation.value, captured) {
                continue;
            }
            divergences.push(Divergence {
                class: observation.class.clone(),
                property: observation.property.clone(),
                value: observation.value.clone(),
                already_protected: ReflectionEngine::is_protected_property(
                    &observation.class,
                    &observation.property,
                ),
                never_treated_as_default: ReflectionEngine::never_treated_as_default(
                    &observation.property,
                ),
            });
        }
    }
    divergences.sort_by(|left, right| {
        left.class
            .cmp(&right.class)
            .then_with(|| left.property.cmp(&right.property))
    });

    let mut db_capture_conflicts = Vec::new();
    if let Some(registry) = &capture {
        for (class, properties) in registry.classes() {
            for (property, captured) in properties {
                let Some(database_value) = database_default_json(db, class, property) else {
                    continue;
                };
                if !values_equal(&database_value, captured) {
                    db_capture_conflicts.push(DbCaptureConflict {
                        class: class.clone(),
                        property: property.clone(),
                        database_value,
                        captured_value: captured.clone(),
                    });
                }
            }
        }
    }
    db_capture_conflicts.sort_by(|left, right| {
        left.class
            .cmp(&right.class)
            .then_with(|| left.property.cmp(&right.property))
    });

    let hostile: BTreeSet<&str> = crate::gen_place::STUDIO_HOSTILE.iter().copied().collect();
    let requested: Vec<String> = ReflectionEngine::get_creatable_classes()
        .map_err(|error| anyhow::anyhow!("reflection database unavailable: {error}"))?
        .into_iter()
        .filter(|class| !hostile.contains(class.as_str()))
        .collect();
    let requested_classes = requested.len();
    let classes_not_instantiated: Vec<String> = requested
        .into_iter()
        .filter(|class| !instantiated.contains(class))
        .collect();

    uncomparable.sort_by(|left, right| {
        left.class
            .cmp(&right.class)
            .then_with(|| left.property.cmp(&right.property))
    });

    let report = DiffReport {
        saved: options.saved.display().to_string(),
        capture: capture_path.as_ref().map(|path| path.display().to_string()),
        capture_missing,
        studio_version: capture.as_ref().and_then(|registry| {
            registry
                .studio_version()
                .map(std::string::ToString::to_string)
        }),
        classes_instantiated: instantiated.len(),
        properties_seen: observed.len(),
        divergences,
        db_capture_conflicts,
        requested_classes,
        classes_not_instantiated,
        uncomparable_values: uncomparable,
    };

    std::fs::create_dir_all(&options.out_dir)?;
    let json = serde_json::to_string_pretty(&report)?;
    std::fs::write(options.out_dir.join(JSON_REPORT), format!("{json}\n"))?;
    std::fs::write(
        options.out_dir.join(MARKDOWN_REPORT),
        render_markdown(&report),
    )?;

    Ok(report)
}

/// The explicitly requested capture, else whatever `rovue_core::defaults`
/// resolves: the machine store first, then a legacy `defaults.json` found above
/// `capture_search_start`. An empty capture behaves like no capture.
fn load_capture(
    options: &DiffOptions,
) -> anyhow::Result<(Option<DefaultRegistry>, Option<PathBuf>)> {
    let path = match &options.capture {
        Some(path) => Some(path.clone()),
        None => defaults::find_capture(&options.capture_search_start),
    };
    let Some(path) = path else {
        return Ok((None, None));
    };

    let registry = DefaultRegistry::load(&path)
        .map_err(|error| anyhow::anyhow!("cannot load capture '{}': {error}", path.display()))?;
    if registry.is_empty() {
        return Ok((None, None));
    }
    Ok((Some(registry), Some(path)))
}

/// A captured value for a property, walking the superclass chain the way the
/// runtime does: a capture keyed by the instantiated class still answers for a
/// property declared on a superclass.
fn capture_lookup<'a>(
    db: &ReflectionDatabase<'_>,
    registry: &'a DefaultRegistry,
    class_name: &str,
    property_name: &str,
) -> Option<&'a Value> {
    let mut current = Some(class_name);
    while let Some(name) = current {
        if let Some(value) = registry.get(name, property_name) {
            return Some(value);
        }
        current = db
            .classes
            .get(name)
            .and_then(|descriptor| descriptor.superclass);
    }
    None
}

/// The reflection database's default for a property, in the capture's JSON
/// shape, or `None` when the database records none (or the type is structural).
fn database_default_json(
    db: &ReflectionDatabase<'_>,
    class_name: &str,
    property_name: &str,
) -> Option<Value> {
    let mut current = Some(class_name);
    while let Some(name) = current {
        let descriptor = db.classes.get(name)?;
        if let Some(default) = descriptor.default_properties.get(property_name) {
            let enum_name = enum_name_for(db, class_name, property_name);
            // The database's value type is a different `rbx_types` release than
            // the place tree's; `Debug` is the conversion both agree on.
            return Some(debug_to_json(default, enum_name.as_deref()));
        }
        current = descriptor.superclass;
    }
    None
}

fn render_markdown(report: &DiffReport) -> String {
    let mut out = String::new();
    out.push_str("# Defaults validation report\n\n");
    out.push_str(&format!("- Saved place: `{}`\n", report.saved));
    match &report.capture {
        Some(path) => out.push_str(&format!("- Capture: `{path}`\n")),
        None => out.push_str("- Capture: not found\n"),
    }
    out.push_str(&format!(
        "- Studio version: {}\n",
        report.studio_version.as_deref().unwrap_or("unknown")
    ));
    out.push_str(&format!(
        "- Classes instantiated: {}\n- Properties seen: {}\n",
        report.classes_instantiated, report.properties_seen
    ));
    out.push_str(&format!(
        "- Divergences: {}\n- Database/capture conflicts: {}\n",
        report.divergences.len(),
        report.db_capture_conflicts.len()
    ));
    out.push_str(&format!(
        "- Classes not instantiated: {} of {}\n- Uncomparable values: {}\n\n",
        report.classes_not_instantiated.len(),
        report.requested_classes,
        report.uncomparable_values.len()
    ));

    if report.capture_missing {
        out.push_str(
            "> No capture was found. Divergences need a capture to compare against; \
             pass `--capture <defaults.json>` or connect Studio once so the capture is stored \
             for this machine.\n\n",
        );
    }

    out.push_str("## Divergences\n\n");
    out.push_str(
        "Properties Studio serialized whose value equals the capture (we would omit \
         them, Studio insists on writing them). These are protected-list candidates.\n\n",
    );
    if report.divergences.is_empty() {
        out.push_str("_None._\n\n");
    } else {
        out.push_str("| Class | Property | Value | Already protected |\n");
        out.push_str("| --- | --- | --- | --- |\n");
        for divergence in &report.divergences {
            out.push_str(&format!(
                "| {} | {} | `{}` | {} |\n",
                divergence.class,
                divergence.property,
                divergence.value,
                if divergence.already_protected {
                    "yes"
                } else {
                    "no"
                }
            ));
        }
        out.push('\n');
    }

    out.push_str("## Context: database vs capture\n\n");
    out.push_str(
        "Where the reflection database's default and the capture disagree. Best effort: \
         a property the database does not describe is not listed.\n\n",
    );
    if report.db_capture_conflicts.is_empty() {
        out.push_str("_None._\n\n");
    } else {
        out.push_str("| Class | Property | Database | Captured |\n");
        out.push_str("| --- | --- | --- | --- |\n");
        for conflict in &report.db_capture_conflicts {
            out.push_str(&format!(
                "| {} | {} | `{}` | `{}` |\n",
                conflict.class, conflict.property, conflict.database_value, conflict.captured_value
            ));
        }
        out.push('\n');
    }

    out.push_str("## Skipped and uncomparable\n\n");
    out.push_str(&format!(
        "Classes not instantiated ({}):\n\n",
        report.classes_not_instantiated.len()
    ));
    if report.classes_not_instantiated.is_empty() {
        out.push_str("_None._\n\n");
    } else {
        out.push_str(&report.classes_not_instantiated.join(", "));
        out.push_str("\n\n");
    }
    out.push_str(&format!(
        "Uncomparable values ({}):\n\n",
        report.uncomparable_values.len()
    ));
    if report.uncomparable_values.is_empty() {
        out.push_str("_None._\n");
    } else {
        out.push_str("| Class | Property | Kind |\n");
        out.push_str("| --- | --- | --- |\n");
        for value in &report.uncomparable_values {
            out.push_str(&format!(
                "| {} | {} | {} |\n",
                value.class, value.property, value.kind
            ));
        }
    }

    out
}
