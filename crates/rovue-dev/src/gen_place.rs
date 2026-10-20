//! Writes the empty "defaults place" Studio fills in when it resaves.
//!
//! The place mirrors `rbx_reflector`'s procedure: a hand-built XML document
//! (`<roblox version="4">`) with one empty `<Item class="X">` per creatable
//! class. Studio opens it, instantiates each class, and — when the place is
//! saved — writes every property it insists on serializing, including values
//! that equal the class default. `rovue-dev diff` then finds those.
//!
//! Two deliberate departures from "one item per class at the root":
//!
//! * Some classes cannot be parented at the place root (an `Attachment` needs
//!   a `BasePart`, an `Animator` a `Humanoid`, `Terrain` a `Workspace`). Those
//!   are injected as children of a host instead, and the host is emitted as a
//!   root item even when it is itself a service (`Workspace`, `StarterPlayer`)
//!   so the injection has somewhere to live.
//! * A few classes are hostile to a bare, script-free place: the settings
//!   singletons hold live editor state, and the rest are editor-internal or
//!   refuse to round-trip. They are listed in [`STUDIO_HOSTILE`] and left out;
//!   `rovue-dev diff` still reports them as "not instantiated".

use rovue_core::reflection::ReflectionEngine;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Default destination, relative to the workspace root.
pub const DEFAULT_OUT: &str = "target/defaults-harness/defaults-place.rbxlx";

/// Classes left out of the place because Studio will not cleanly instantiate
/// or resave them in a bare place. Matching is by exact class name, so a name
/// that is not present in the reflection database is simply inert; the report
/// lists only the ones that matched.
pub const STUDIO_HOSTILE: &[&str] = &[
    // Settings singletons: they hold live editor state and are not created by
    // a place load.
    "DebugSettings",
    "GameSettings",
    "Studio",
    // Editor-internal debug helper.
    "DebuggerWatch",
    // Package management state that only exists inside a published package.
    "PackageLink",
    // Ads services/objects that require an ad configuration to load.
    "AdService",
    "AdPortal",
    "AdGui",
    // Script/runtime classes that Studio declines to create empty.
    "AuroraScript",
    "VoiceSource",
];

/// `(host, [child, ...])` relations injected as nested items because the child
/// cannot be parented at the place root. Children listed here are never also
/// emitted as root items; hosts are always emitted as root items.
pub const CHILD_INJECTIONS: &[(&str, &[&str])] = &[
    ("Part", &["Attachment", "Bone"]),
    (
        "MeshPart",
        &["BaseWrap", "WrapLayer", "WrapTarget", "WrapDeformer"],
    ),
    ("Humanoid", &["Animator"]),
    ("Workspace", &["Terrain"]),
    (
        "StarterPlayer",
        &["StarterPlayerScripts", "StarterCharacterScripts"],
    ),
];

/// Stable identifier for one emitted item.
#[derive(Debug, Clone)]
struct Node {
    class: String,
    referent: usize,
    children: Vec<Node>,
}

/// What [`generate`] did, for the caller to print and for tests to assert on.
#[derive(Debug, Clone)]
pub struct GenPlaceReport {
    pub out: PathBuf,
    /// Creatable classes the reflection database offers (before the skip list).
    pub class_count: usize,
    /// `<Item>` elements written.
    pub item_count: usize,
    /// Skip-list classes that actually exist and were left out.
    pub skipped: Vec<String>,
    /// Classes emitted as a child of a host instead of at the root.
    pub hosted: Vec<String>,
}

/// Writes the place to `out`, creating parent directories as needed.
pub fn generate(out: &Path) -> anyhow::Result<GenPlaceReport> {
    let classes = ReflectionEngine::get_creatable_classes()
        .map_err(|error| anyhow::anyhow!("reflection database unavailable: {error}"))?;
    let class_count = classes.len();

    let hostile: BTreeSet<&str> = STUDIO_HOSTILE.iter().copied().collect();
    let skipped: Vec<String> = classes
        .iter()
        .filter(|class| hostile.contains(class.as_str()))
        .cloned()
        .collect();

    let mut hosted: BTreeSet<&str> = BTreeSet::new();
    for (_, children) in CHILD_INJECTIONS {
        hosted.extend(children.iter().copied());
    }

    // Hosts first (services among them are not creatable and would be missing
    // otherwise), then every remaining creatable class that is neither skipped
    // nor hosted. Sorted so the output — and therefore every referent — is
    // stable across runs.
    let mut top_level: BTreeSet<String> = BTreeSet::new();
    for (host, _) in CHILD_INJECTIONS {
        top_level.insert((*host).to_string());
    }
    for class in &classes {
        if hostile.contains(class.as_str()) || hosted.contains(class.as_str()) {
            continue;
        }
        top_level.insert(class.clone());
    }

    let mut referent = 0usize;
    let mut nodes = Vec::with_capacity(top_level.len());
    for class in &top_level {
        let mut node = Node {
            class: class.clone(),
            referent,
            children: Vec::new(),
        };
        referent += 1;
        for (host, children) in CHILD_INJECTIONS {
            if host != class {
                continue;
            }
            let mut ordered: Vec<&str> = children.to_vec();
            ordered.sort_unstable();
            for child in ordered {
                node.children.push(Node {
                    class: child.to_string(),
                    referent,
                    children: Vec::new(),
                });
                referent += 1;
            }
        }
        nodes.push(node);
    }

    let mut xml = String::from("<roblox version=\"4\">\n");
    for node in &nodes {
        render(node, 1, &mut xml);
    }
    xml.push_str("</roblox>\n");

    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(out, xml)?;

    Ok(GenPlaceReport {
        out: out.to_path_buf(),
        class_count,
        item_count: referent,
        skipped,
        hosted: hosted.iter().map(|name| (*name).to_string()).collect(),
    })
}

fn render(node: &Node, depth: usize, out: &mut String) {
    let pad = "\t".repeat(depth);
    out.push_str(&format!(
        "{pad}<Item class=\"{}\" referent=\"{}\">\n",
        escape(&node.class),
        node.referent
    ));
    for child in &node.children {
        render(child, depth + 1, out);
    }
    out.push_str(&format!("{pad}</Item>\n"));
}

/// Escapes the characters that would end the attribute or the element. Roblox
/// class names are alphanumeric, but a place that cannot be decoded because of
/// one character is a bad failure mode.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            other => escaped.push(other),
        }
    }
    escaped
}
