//! Packed instance storage: `<instance>/pack.rbxm` and `pack.rbxmx`.
//!
//! A folder that holds one of these files is an *instance*, not a container of
//! children: the file carries the class, the name, every property, the
//! attributes, the tags and the entire subtree. The folder name is the instance
//! name in the DataModel (the style Rojo uses for model files, with a fixed
//! stem so a folder can never be mistaken for one).
//!
//! Reads go through the same rbx-dom decoders as [`crate::model_import`], so a
//! packed model and an imported one keep every value the format can express.
//! Writes are atomic (temporary file in the same directory, then rename): the
//! development loop watches this directory, and a half-written binary model
//! would surface as a decode error on the next event.

use crate::config::{ModelFormat, ModelsConfig, RovueConfig};
use crate::dom::{RovueDom, RovueNode};
use crate::reflection::ReflectionEngine;
use crate::{Result, RovueError};
use rbx_dom_weak::types::{Ref, Tags, Variant};
use rbx_dom_weak::{ustr, Instance, InstanceBuilder, WeakDom};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// The fixed stem of a packed model. Keeping it constant is what makes the
/// folder the instance name and lets the parser recognize a model without a
/// sidecar file.
pub const MODEL_STEM: &str = "pack";

/// The attribute map property rbx-dom uses for `Instance:GetAttributes()`.
pub const ATTRIBUTES_PROPERTY: &str = "Attributes";
/// The tag list property rbx-dom uses for `CollectionService`.
pub const TAGS_PROPERTY: &str = "Tags";

/// A packed model found on disk, already decoded.
#[derive(Debug)]
pub struct PackedModel {
    /// The directory that represents the instance (`src/Workspace/Terrain`).
    pub root_dir: PathBuf,
    /// The `pack.rbxm`/`pack.rbxmx` file inside it.
    pub file: PathBuf,
    pub format: ModelFormat,
    /// Decoded model. Its root children are the instances stored in the file;
    /// a well-formed pack has exactly one.
    pub dom: WeakDom,
    /// The instance the folder represents (the first root of the file).
    pub root_ref: Ref,
}

impl PackedModel {
    pub fn read(root_dir: &Path, file: PathBuf, format: ModelFormat) -> Result<Self> {
        let dom = read_dom(&file)?;
        let root_ref = dom.root().children().first().copied().ok_or_else(|| {
            RovueError::Generic(format!(
                "Packed model '{}' holds no instance; expected one root instance.",
                file.display()
            ))
        })?;
        Ok(Self {
            root_dir: root_dir.to_path_buf(),
            file,
            format,
            dom,
            root_ref,
        })
    }

    /// The instance stored in the file, with the folder as its canonical name.
    pub fn root_name(&self) -> String {
        self.root_dir
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| MODEL_STEM.to_string())
    }

    /// Every root stored in the file. More than one is a modelling mistake, but
    /// reading must not lose the rest silently: the caller can report it.
    pub fn roots(&self) -> &[Ref] {
        self.dom.root().children()
    }
}

/// A packed instance reduced to what a tree view needs: a name, a class and
/// children, with no variants or refs.
///
/// `sourcemap`, `ls` and `tree` render a packed folder, but none of them should
/// have to depend on `rbx-dom` to do it. Converting the file once here keeps the
/// model representation in one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedTreeNode {
    pub name: String,
    pub class_name: String,
    pub children: Vec<PackedTreeNode>,
}

impl PackedTreeNode {
    /// The tree stored in the file, named after the folder that represents it.
    pub fn from_pack(packed: &PackedModel) -> Self {
        let name = packed.root_name();
        match Self::from_instance(&packed.dom, packed.root_ref) {
            Some(mut node) => {
                node.name = name;
                node
            }
            None => Self {
                name,
                class_name: "Folder".to_string(),
                children: Vec::new(),
            },
        }
    }

    fn from_instance(dom: &WeakDom, referent: Ref) -> Option<Self> {
        let instance = dom.get_by_ref(referent)?;
        Some(Self {
            name: instance.name.clone(),
            class_name: instance.class.to_string(),
            children: instance
                .children()
                .iter()
                .filter_map(|child| Self::from_instance(dom, *child))
                .collect(),
        })
    }
}

/// True when `path` names a `pack.rbxm`/`pack.rbxmx` file.
///
/// Unlike [`is_packed_file`] this does not touch the disk, so the watcher can
/// classify a removal whose path is already gone.
pub fn is_packed_path(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.eq_ignore_ascii_case(MODEL_STEM))
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("rbxm") || extension.eq_ignore_ascii_case("rbxmx")
            })
}

/// True when `path` is a `pack.rbxm`/`pack.rbxmx` file.
///
/// Such a file is never an instance of its own: the folder that holds it is the
/// instance, and the generic `*.rbxm` scan must not add a second one named
/// "pack".
pub fn is_packed_file(path: &Path) -> bool {
    path.is_file() && is_packed_path(path)
}

/// True for the `pack.rbxm.<pid>.tmp` file [`write_dom`] publishes from.
///
/// The atomic write renames the temp file over the destination, so the watcher
/// reports a rename pair rather than a plain file change.
pub fn is_packed_temp(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            let lower = name.to_ascii_lowercase();
            lower.ends_with(".tmp")
                && (lower.starts_with("pack.rbxm.") || lower.starts_with("pack.rbxmx."))
        })
}

/// The packed file of a directory, if it has one.
///
/// `pack.rbxm` wins over `pack.rbxmx` so a folder holding both still parses
/// deterministically; `rovue check` reports the pair as RV061.
pub fn find_in_dir(dir: &Path) -> Option<(PathBuf, ModelFormat)> {
    let entries = fs::read_dir(dir).ok()?;
    let mut binary = None;
    let mut xml = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        if !stem.is_some_and(|stem| stem.eq_ignore_ascii_case(MODEL_STEM)) {
            continue;
        }
        match path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("rbxm") => binary = Some(path),
            Some("rbxmx") => xml = Some(path),
            _ => {}
        }
    }
    binary
        .map(|path| (path, ModelFormat::Rbxm))
        .or_else(|| xml.map(|path| (path, ModelFormat::Rbxmx)))
}

/// The nearest packed model at or above `dir`, stopping at `watch_dir`.
///
/// A directory below a model folder cannot exist (the model is atomic), so the
/// first match climbing from the instance is the model that owns it.
pub fn find_ancestor(watch_dir: &Path, dir: &Path) -> Option<ModelFileLocation> {
    let mut current = Some(dir.to_path_buf());
    while let Some(candidate) = current {
        if let Some((file, format)) = find_in_dir(&candidate) {
            return Some(ModelFileLocation {
                root_dir: candidate.to_path_buf(),
                file,
                format,
            });
        }
        if candidate == watch_dir {
            break;
        }
        let Some(parent) = candidate.parent() else {
            break;
        };
        // The watcher reports absolute, canonical paths while `watch_dir` is
        // usually the relative `src` from `rovue.yaml`. Comparing the raw
        // spellings stopped at the first level, so a file one folder below a
        // model root looked like a normal instance.
        if !crate::sync::SyncEngine::path_is_inside_watch_dir(parent, watch_dir) {
            break;
        }
        current = Some(parent.to_path_buf());
    }
    None
}

/// Where a packed model lives, without the decoded contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFileLocation {
    pub root_dir: PathBuf,
    pub file: PathBuf,
    pub format: ModelFormat,
}

/// The `.rbxm`/`.rbxmx` pair in one folder, ready to be reported.
pub fn competing_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem.eq_ignore_ascii_case(MODEL_STEM))
                && path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        extension.eq_ignore_ascii_case("rbxm")
                            || extension.eq_ignore_ascii_case("rbxmx")
                    })
        })
        .collect();
    files.sort();
    files
}

/// The model policy that applies to one disk directory.
///
/// `None` means models are refused there (`models: false`) or the path is
/// outside the rules. A configuration-less caller keeps the old builder
/// behavior: packed folders are recognized everywhere.
pub fn policy_for(
    config: Option<&RovueConfig>,
    project_root: Option<&Path>,
    dir: &Path,
) -> Option<ModelsConfig> {
    let config = config?;
    let project_root = project_root?;
    let relative = dir
        .strip_prefix(project_root)
        .map(|path| crate::config::normalize_config_path(&path.display().to_string()))
        .unwrap_or_else(|_| crate::config::normalize_config_path(&dir.display().to_string()));
    config.policy_for_disk_path(&relative).models
}

/// Expand a packed model into `RovueDom` nodes so the sync engine, the diff and
/// the source map can address it like any other instance.
///
/// `project_root` is the directory `rovue.yaml` paths are relative to; it lets
/// an `Instance` property inside the file be spelled as the same disk path the
/// ordinary writer would produce.
pub fn expand_into(dom: &mut RovueDom, packed: &PackedModel, project_root: &Path) {
    let root_name = packed.root_name();
    let mut ref_paths = HashMap::new();
    let mut occupied = HashSet::new();
    occupied.insert(packed.root_dir.clone());
    collect_ref_paths(
        &packed.dom,
        packed.root_ref,
        &packed.root_dir,
        &mut ref_paths,
        &mut occupied,
    );
    expand_instance(
        dom,
        &packed.dom,
        packed.root_ref,
        &packed.root_dir,
        Some(root_name.as_str()),
        &packed.root_dir,
        project_root,
        &ref_paths,
    );
}

fn collect_ref_paths(
    source: &WeakDom,
    referent: Ref,
    path: &Path,
    paths: &mut HashMap<Ref, PathBuf>,
    occupied: &mut HashSet<PathBuf>,
) {
    let Some(instance) = source.get_by_ref(referent) else {
        return;
    };
    paths.insert(referent, path.to_path_buf());
    for child_ref in instance.children() {
        let Some(child) = source.get_by_ref(*child_ref) else {
            continue;
        };
        let mut child_path = path.join(&child.name);
        let mut suffix = 2;
        while occupied.contains(&child_path) {
            child_path = path.join(format!("{}~{}", child.name, suffix));
            suffix += 1;
        }
        occupied.insert(child_path.clone());
        collect_ref_paths(source, *child_ref, &child_path, paths, occupied);
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_instance(
    dom: &mut RovueDom,
    source: &WeakDom,
    referent: Ref,
    path: &Path,
    name_override: Option<&str>,
    model_root: &Path,
    project_root: &Path,
    ref_paths: &HashMap<Ref, PathBuf>,
) {
    let Some(instance) = source.get_by_ref(referent) else {
        return;
    };

    let name = name_override
        .map(str::to_string)
        .unwrap_or_else(|| instance.name.clone());
    let (script_content, attributes, tags) = node_state(instance);

    // The file is the truth for every value. Converting at parse time is what
    // lets an ordinary push send a packed model to Studio without a second
    // code path; the builder still grafts the original variants.
    let mut properties = std::collections::BTreeMap::new();
    for (key, value) in &instance.properties {
        if key == ATTRIBUTES_PROPERTY || key == TAGS_PROPERTY || key == "Source" {
            continue;
        }
        if let Some(value) = crate::model_import::variant_to_yaml(value, project_root, ref_paths) {
            properties.insert(key.to_string(), value);
        }
    }

    dom.insert_node(RovueNode {
        name,
        class_name: instance.class.to_string(),
        path: path.to_path_buf(),
        script_content,
        properties,
        attributes,
        tags,
        children: Vec::new(),
        model_root: Some(model_root.to_path_buf()),
    });

    for child_ref in instance.children() {
        let Some(child) = source.get_by_ref(*child_ref) else {
            continue;
        };
        let mut child_path = path.join(&child.name);
        let mut suffix = 2;
        while dom.nodes.contains_key(&child_path) {
            child_path = path.join(format!("{}~{}", child.name, suffix));
            suffix += 1;
        }
        expand_instance(
            dom,
            source,
            *child_ref,
            &child_path,
            None,
            model_root,
            project_root,
            ref_paths,
        );
    }
}

/// State the diff compares, read straight from the packed instance: script
/// source, attributes and tags.
type NodeState = (
    Option<String>,
    Option<std::collections::BTreeMap<String, serde_yaml::Value>>,
    Option<Vec<String>>,
);

/// The state the diff compares, read straight from the packed instance.
fn node_state(instance: &Instance) -> NodeState {
    let script = instance
        .properties
        .get(&ustr("Source"))
        .and_then(|value| match value {
            Variant::String(source) => Some(source.clone()),
            _ => None,
        });

    let attributes = instance
        .properties
        .get(&ustr(ATTRIBUTES_PROPERTY))
        .and_then(|value| match value {
            Variant::Attributes(map) => {
                let mut converted = std::collections::BTreeMap::new();
                for (key, value) in map.iter() {
                    if let Some(value) = crate::model_import::variant_to_yaml(
                        value,
                        Path::new("."),
                        &Default::default(),
                    ) {
                        converted.insert(key.clone(), value);
                    }
                }
                (!converted.is_empty()).then_some(converted)
            }
            _ => None,
        });

    let tags = instance
        .properties
        .get(&ustr(TAGS_PROPERTY))
        .and_then(|value| match value {
            Variant::Tags(tags) => {
                let list: Vec<String> = tags.iter().map(str::to_string).collect();
                (!list.is_empty()).then_some(list)
            }
            _ => None,
        });

    (script, attributes, tags)
}

/// The directory `rovue.yaml` paths are relative to, derived from the watch
/// directory and the project's `root`.
pub fn project_root_for(watch_dir: &Path, config: &RovueConfig) -> PathBuf {
    let root = crate::config::normalize_config_path(&config.root.display().to_string());
    if root.is_empty() || root == "." {
        watch_dir.to_path_buf()
    } else if watch_dir.ends_with(&config.root) {
        watch_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| watch_dir.to_path_buf())
    } else {
        watch_dir.to_path_buf()
    }
}

/// The model that owns `disk_dir`, with the policy that applies to it.
///
/// The policy is checked at the model root, not at the instance: `models:
/// false` on a folder means a stray `pack.rbxm` there is not a model (it is
/// reported by `rovue check` instead).
pub fn location_for(
    watch_dir: &Path,
    config: &RovueConfig,
    disk_dir: &Path,
) -> Option<(ModelFileLocation, ModelsConfig)> {
    let project_root = project_root_for(watch_dir, config);
    let location = find_ancestor(watch_dir, disk_dir)?;
    let relative = location
        .root_dir
        .strip_prefix(&project_root)
        .map(|path| crate::config::normalize_config_path(&path.display().to_string()))
        .unwrap_or_else(|_| {
            crate::config::normalize_config_path(&location.root_dir.display().to_string())
        });
    let models = config.policy_for_disk_path(&relative).models?;
    Some((location, models))
}

/// Read a model file into a `WeakDom`.
pub fn read_dom(path: &Path) -> Result<WeakDom> {
    crate::model_import::read_dom(path)
}

/// Resolve migration sources that the binary format cannot represent.
///
/// `rbx_binary` panics when a migration source points at a property the
/// reflection database says never serializes. The only such pair today is
/// `Decal.ColorMap` -> `ColorMapContent`, and `ColorMap` is Studio's legacy
/// spelling of `Texture`, so its value is carried over to `TextureContent`
/// instead of being lost. Anything else is dropped, since it cannot reach
/// Studio in any form.
pub fn resolve_unserializable_migrations(dom: &mut WeakDom) {
    let doomed: Vec<(Ref, rbx_dom_weak::Ustr)> = dom
        .descendants()
        .flat_map(|instance| {
            instance
                .properties
                .keys()
                .filter(|name| {
                    crate::reflection::ReflectionEngine::is_unserializable_migration(
                        instance.class.as_str(),
                        name.as_str(),
                    )
                })
                .map(|name| (instance.referent(), *name))
                .collect::<Vec<_>>()
        })
        .collect();

    for (referent, name) in doomed {
        let Some(instance) = dom.get_by_ref_mut(referent) else {
            continue;
        };
        let value = instance.properties.remove(&name);

        if instance.class.as_str() == "Decal" && name.as_str() == "ColorMap" {
            let content = match value {
                Some(Variant::String(uri)) if !uri.trim().is_empty() => {
                    Some(rbx_dom_weak::types::Content::from(uri))
                }
                Some(Variant::Content(content)) => Some(content),
                _ => None,
            };
            if let Some(content) = content {
                instance
                    .properties
                    .entry(ustr("TextureContent"))
                    .or_insert(Variant::Content(content));
            }
        }
    }
}

/// Write `roots` to `path`, atomically.
///
/// The temporary file lives beside the destination so the rename stays on one
/// volume. On Windows a rename onto an existing file fails, so the destination
/// is removed first; the watcher sees one creation event for the final name,
/// not a stream of partial writes.
pub fn write_dom(dom: &mut WeakDom, roots: &[Ref], path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let temporary = path.with_file_name(format!(
        "{}.{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(MODEL_STEM),
        std::process::id()
    ));

    {
        let file = File::create(&temporary)?;
        let mut writer = BufWriter::new(file);
        let xml = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rbxmx"));
        let result = if xml {
            rbx_xml::to_writer_default(&mut writer, dom, roots)
                .map_err(|error| RovueError::Generic(format!("XML model encode error: {error}")))
        } else {
            resolve_unserializable_migrations(dom);
            rbx_binary::to_writer(&mut writer, dom, roots)
                .map_err(|error| RovueError::Generic(format!("Binary model encode error: {error}")))
        };
        writer.flush()?;
        result?;
    }

    if fs::rename(&temporary, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&temporary, path)?;
    }
    Ok(())
}

/// Keep only `depth` descendant levels below `root_ref`.
pub fn prune_depth(dom: &mut WeakDom, root_ref: Ref, depth: u32) {
    let children = dom
        .get_by_ref(root_ref)
        .map(|instance| instance.children().to_vec())
        .unwrap_or_default();
    if depth == 0 {
        for child in children {
            dom.destroy(child);
        }
    } else {
        for child in children {
            prune_depth(dom, child, depth - 1);
        }
    }
}

/// The instance a disk path addresses inside a packed model.
///
/// `root_dir` is the model folder; `disk_path` is that folder or a synthetic
/// descendant (`src/Weapon/Grip`, even though `Grip` has no directory).
pub fn find_instance<'a>(
    dom: &'a WeakDom,
    root_ref: Ref,
    root_dir: &Path,
    disk_path: &Path,
) -> Option<&'a Instance> {
    let relative = disk_path.strip_prefix(root_dir).ok()?;
    let mut current = dom.get_by_ref(root_ref)?;
    for component in relative.components() {
        let name = component.as_os_str().to_string_lossy();
        let next = current.children().iter().find_map(|child| {
            dom.get_by_ref(*child)
                .filter(|instance| instance.name == name)
        })?;
        current = next;
    }
    Some(current)
}

/// The same lookup, mutable.
pub fn find_instance_ref(
    dom: &WeakDom,
    root_ref: Ref,
    root_dir: &Path,
    disk_path: &Path,
) -> Option<Ref> {
    find_instance(dom, root_ref, root_dir, disk_path).map(|instance| instance.referent())
}

/// Create the instance at `disk_path` (and any missing parents) if it is not
/// there yet. The root instance is `root_ref`; its name is left untouched.
pub fn ensure_instance(
    dom: &mut WeakDom,
    root_ref: Ref,
    root_dir: &Path,
    disk_path: &Path,
    class_name: &str,
) -> Ref {
    let Ok(relative) = disk_path.strip_prefix(root_dir) else {
        return root_ref;
    };
    let components: Vec<_> = relative.components().collect();
    let mut parent = root_ref;
    for (index, component) in components.iter().enumerate() {
        let name = component.as_os_str().to_string_lossy().to_string();
        let is_leaf = index + 1 == components.len();
        let existing = dom.get_by_ref(parent).and_then(|instance| {
            instance.children().iter().find_map(|child| {
                dom.get_by_ref(*child)
                    .filter(|instance| instance.name == name)
                    .map(|instance| instance.referent())
            })
        });
        parent = match existing {
            Some(referent) => referent,
            None => dom.insert(
                parent,
                InstanceBuilder::new(if is_leaf { class_name } else { "Folder" }).with_name(name),
            ),
        };
    }
    parent
}

/// Apply a Studio update to one instance of a packed model.
#[allow(clippy::too_many_arguments)]
pub fn apply_studio_state(
    dom: &mut WeakDom,
    referent: Ref,
    class_name: &str,
    properties: Option<&std::collections::BTreeMap<String, JsonValue>>,
    reset_properties: &[String],
    attributes: Option<&std::collections::BTreeMap<String, JsonValue>>,
    removed_attributes: &[String],
    tags: Option<&[String]>,
    script: Option<&str>,
) {
    if let Some(source) = script {
        if let Some(instance) = dom.get_by_ref_mut(referent) {
            instance
                .properties
                .insert("Source".into(), Variant::String(source.to_string()));
        }
    }

    if let Some(properties) = properties {
        for (key, value) in properties {
            if !ReflectionEngine::is_writable_property(class_name, key)
                || ReflectionEngine::is_derived_alias_property(class_name, key)
            {
                continue;
            }
            let json_value = match serde_json::to_value(value) {
                Ok(value) => value,
                Err(_) => continue,
            };
            let (normalized_key, normalized_value) =
                ReflectionEngine::normalize_script_property(class_name, key, &json_value);
            let canonical_key =
                ReflectionEngine::canonicalize_property_name(class_name, &normalized_key);

            if !ReflectionEngine::never_treated_as_default(&canonical_key)
                && !ReflectionEngine::is_protected_property(class_name, key)
                && ReflectionEngine::is_captured_default(class_name, key, value)
            {
                if let Some(instance) = dom.get_by_ref_mut(referent) {
                    instance.properties.remove(&ustr(canonical_key.as_str()));
                }
                continue;
            }

            let Ok(yaml_value) = serde_yaml::to_value(normalized_value) else {
                continue;
            };
            let Some(variant) =
                ReflectionEngine::property_to_variant(class_name, &canonical_key, &yaml_value)
            else {
                continue;
            };
            if let Some(instance) = dom.get_by_ref_mut(referent) {
                instance.properties.insert(ustr(&canonical_key), variant);
            }
        }
    }

    for name in reset_properties {
        if ReflectionEngine::never_treated_as_default(name)
            || ReflectionEngine::is_protected_property(class_name, name)
        {
            continue;
        }
        let canonical = ReflectionEngine::canonicalize_property_name(class_name, name);
        if let Some(instance) = dom.get_by_ref_mut(referent) {
            instance.properties.remove(&ustr(canonical.as_str()));
        }
    }

    if attributes.is_some() || !removed_attributes.is_empty() {
        let mut map = dom
            .get_by_ref(referent)
            .and_then(|instance| instance.properties.get(&ustr(ATTRIBUTES_PROPERTY)))
            .and_then(|value| match value {
                Variant::Attributes(map) => Some(map.clone()),
                _ => None,
            })
            .unwrap_or_default();
        if let Some(attributes) = attributes {
            for (key, value) in attributes {
                if let Ok(yaml_value) = serde_yaml::to_value(value) {
                    if let Some(variant) =
                        crate::reflection::yaml_value_to_variant_fallback(&yaml_value)
                    {
                        map.insert(key.to_string(), variant);
                    }
                }
            }
        }
        for name in removed_attributes {
            map.remove(name.as_str());
        }
        if let Some(instance) = dom.get_by_ref_mut(referent) {
            if map.is_empty() {
                instance.properties.remove(&ustr(ATTRIBUTES_PROPERTY));
            } else {
                instance
                    .properties
                    .insert(ustr(ATTRIBUTES_PROPERTY), Variant::Attributes(map));
            }
        }
    }

    if let Some(tags) = tags {
        if let Some(instance) = dom.get_by_ref_mut(referent) {
            if tags.is_empty() {
                instance.properties.remove(&ustr(TAGS_PROPERTY));
            } else {
                instance.properties.insert(
                    ustr(TAGS_PROPERTY),
                    Variant::Tags(Tags::from(tags.to_vec())),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn packed_part() -> WeakDom {
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        let mut builder = InstanceBuilder::new("Part")
            .with_name("Tool")
            .with_property("Anchored", Variant::Bool(true));
        let grip = InstanceBuilder::new("Part")
            .with_name("Grip")
            .with_property(
                "Size",
                Variant::Vector3(rbx_dom_weak::types::Vector3::new(1.0, 2.0, 3.0)),
            );
        builder.add_child(grip);
        dom.insert(dom.root_ref(), builder);
        dom
    }

    #[test]
    fn a_packed_model_round_trips_through_both_formats() {
        for format in [ModelFormat::Rbxm, ModelFormat::Rbxmx] {
            let temp = tempdir().unwrap();
            let dir = temp.path().join("Tool");
            fs::create_dir_all(&dir).unwrap();
            let file = dir.join(format!("{MODEL_STEM}.{}", format.extension()));

            let mut dom = packed_part();
            let roots = dom.root().children().to_vec();
            write_dom(&mut dom, &roots, &file).unwrap();

            let found = find_in_dir(&dir).expect("pack is recognized");
            assert_eq!(found.1, format);
            let packed = PackedModel::read(&dir, found.0, found.1).unwrap();
            assert_eq!(packed.root_name(), "Tool");
            let instance = packed.dom.get_by_ref(packed.root_ref).unwrap();
            assert_eq!(instance.class, "Part");
            assert_eq!(instance.children().len(), 1);

            let mut rovue = RovueDom::new();
            expand_into(&mut rovue, &packed, temp.path());
            assert_eq!(rovue.nodes.len(), 2);
            let root = rovue.get_node(&dir).unwrap();
            assert_eq!(root.class_name, "Part");
            assert_eq!(root.model_root.as_deref(), Some(dir.as_path()));
            assert!(rovue.get_node(&dir.join("Grip")).is_some());
        }
    }

    #[test]
    fn a_binary_pack_wins_over_the_xml_one() {
        let temp = tempdir().unwrap();
        let dir = temp.path().join("Both");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("pack.rbxm"), b"binary").unwrap();
        fs::write(dir.join("pack.rbxmx"), b"<xml/>").unwrap();
        assert!(find_in_dir(&dir).unwrap().0.ends_with("pack.rbxm"));
        assert_eq!(competing_files(&dir).len(), 2);
    }

    #[test]
    fn an_ancestor_lookup_finds_the_owning_model() {
        let temp = tempdir().unwrap();
        let watch = temp.path().join("src");
        let model = watch.join("Tool");
        fs::create_dir_all(&model).unwrap();
        fs::write(model.join("pack.rbxm"), b"binary").unwrap();

        let location = find_ancestor(&watch, &model.join("Grip")).expect("model found");
        assert_eq!(location.root_dir, model);
        assert!(find_ancestor(&watch, &watch.join("Plain")).is_none());
    }

    #[test]
    fn instance_lookup_and_creation_follow_the_disk_path() {
        let mut dom = packed_part();
        let root = dom.root().children()[0];
        let dir = Path::new("src").join("Tool");

        let grip = find_instance(&dom, root, &dir, &dir.join("Grip")).expect("grip");
        assert_eq!(grip.name, "Grip");

        let created = ensure_instance(&mut dom, root, &dir, &dir.join("Bolt"), "Part");
        assert_eq!(dom.get_by_ref(created).unwrap().name, "Bolt");
        assert!(find_instance(&dom, root, &dir, &dir.join("Bolt")).is_some());
    }

    #[test]
    fn a_studio_update_lands_on_the_packed_instance() {
        let mut dom = packed_part();
        let root = dom.root().children()[0];
        let mut properties = std::collections::BTreeMap::new();
        properties.insert("Anchored".to_string(), JsonValue::Bool(false));

        apply_studio_state(
            &mut dom,
            root,
            "Part",
            Some(&properties),
            &[],
            None,
            &[],
            Some(&["Edited".to_string()]),
            None,
        );

        let instance = dom.get_by_ref(root).unwrap();
        assert_eq!(
            instance.properties.get(&ustr("Anchored")),
            Some(&Variant::Bool(false))
        );
        match instance.properties.get(&ustr(TAGS_PROPERTY)) {
            Some(Variant::Tags(tags)) => assert!(tags.iter().any(|tag| tag == "Edited")),
            other => panic!("tags missing: {other:?}"),
        }
    }

    #[test]
    fn a_pack_is_found_from_a_descendant_directory() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let model = root.join("src/Workspace/Tool");
        std::fs::create_dir_all(model.join("Grip/Bolt")).unwrap();
        std::fs::write(model.join("pack.rbxm"), []).unwrap();
        let found = find_ancestor(&root.join("src"), &model.join("Grip/Bolt")).expect("model");
        assert_eq!(found.root_dir, model);
    }

    #[test]
    fn the_search_stops_at_the_watch_root() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let watch = root.join("src");
        std::fs::create_dir_all(watch.join("Thing")).unwrap();
        // A pack *above* the watch root is not part of this project.
        std::fs::write(root.join("pack.rbxm"), []).unwrap();
        assert!(find_ancestor(&watch, &watch.join("Thing")).is_none());
    }

    #[test]
    fn a_pack_name_is_recognized_even_when_the_file_is_gone() {
        // The watcher classifies a removal after the path vanished, so the
        // name alone has to be enough.
        assert!(is_packed_path(Path::new("src/Tool/pack.rbxm")));
        assert!(is_packed_path(Path::new("src/Tool/PACK.RBXM")));
        assert!(is_packed_path(Path::new("src/Tool/pack.rbxmx")));
        assert!(!is_packed_path(Path::new("src/Tool/Tool.rbxm")));
        assert!(!is_packed_path(Path::new("src/Tool/pack.rbxm.12.tmp")));
        assert!(
            !is_packed_file(Path::new("src/Tool/pack.rbxm")),
            "is_packed_file also requires a real file"
        );
        assert!(is_packed_temp(Path::new("src/Tool/pack.rbxm.12.tmp")));
        assert!(!is_packed_temp(Path::new("src/Tool/pack.rbxm")));
    }

    /// Studio rejects a `.rbxm` whose `Content` properties are written with
    /// the old String type, reporting `Unexpected format 1 (expected 34)` and
    /// refusing to open the file. Inspect the chunks so the assertion is about
    /// bytes on disk: an older writer could read back what it wrote.
    #[test]
    fn content_properties_are_written_with_the_content_binary_type() {
        let temp = tempdir().unwrap();
        let file = temp.path().join("pack.rbxm");
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        let decal = InstanceBuilder::new("Decal")
            .with_name("Icon")
            .with_property(
                "TextureContent",
                Variant::Content(rbx_dom_weak::types::Content::from(
                    "rbxassetid://7072718412",
                )),
            )
            // A legacy alias that migrates to a property the database marks as
            // never serialized; writing it used to panic the serializer.
            .with_property(
                "ColorMap",
                Variant::String("rbxassetid://7072718412".to_string()),
            );
        dom.insert(dom.root_ref(), decal);
        let roots = dom.root().children().to_vec();
        write_dom(&mut dom, &roots, &file).unwrap();

        let properties = binary_property_types(&fs::read(&file).unwrap());
        assert_eq!(
            properties.get("TextureContent").copied(),
            Some(0x22),
            "Content properties must use binary type 0x22"
        );
        assert!(
            !properties.contains_key("ColorMap"),
            "an unserializable migration source must be dropped, not written"
        );
    }

    /// `Decal.ColorMap` is the legacy spelling of `Decal.Texture`. The
    /// database's migration target (`ColorMapContent`) never serializes, so the
    /// image has to move to `TextureContent` rather than being dropped.
    #[test]
    fn a_legacy_decal_color_map_survives_as_texture_content() {
        let temp = tempdir().unwrap();
        let file = temp.path().join("pack.rbxm");
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        let decal = InstanceBuilder::new("Decal")
            .with_name("Icon")
            .with_property("ColorMap", Variant::String("rbxassetid://42".to_string()));
        dom.insert(dom.root_ref(), decal);
        let roots = dom.root().children().to_vec();
        write_dom(&mut dom, &roots, &file).unwrap();

        let packed = read_dom(&file).unwrap();
        let decal = packed
            .descendants()
            .find(|instance| instance.class.as_str() == "Decal")
            .expect("the decal round-trips");
        assert_eq!(
            decal.properties.get(&ustr("TextureContent")),
            Some(&Variant::Content(rbx_dom_weak::types::Content::from(
                "rbxassetid://42"
            ))),
            "the legacy spelling must not lose the image"
        );
        assert!(
            !decal.properties.contains_key(&ustr("ColorMap")),
            "the property the binary format cannot express must not be written"
        );
    }

    /// `property name -> type byte` for every PROP chunk in a binary model.
    fn binary_property_types(bytes: &[u8]) -> std::collections::HashMap<String, u8> {
        let mut properties = std::collections::HashMap::new();
        // Header: magic, version, class count, instance count, reserved.
        let mut offset = 32;
        while offset + 16 <= bytes.len() {
            let name = &bytes[offset..offset + 4];
            let compressed =
                u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
            let uncompressed =
                u32::from_le_bytes(bytes[offset + 8..offset + 12].try_into().unwrap()) as usize;
            offset += 16;

            let raw = if compressed == 0 {
                let data = bytes[offset..offset + uncompressed].to_vec();
                offset += uncompressed;
                data
            } else {
                let data =
                    lz4_flex::block::decompress(&bytes[offset..offset + compressed], uncompressed)
                        .expect("chunk decompresses");
                offset += compressed;
                data
            };

            if name == b"PROP".as_slice() {
                let name_len = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
                let property = String::from_utf8(raw[8..8 + name_len].to_vec()).unwrap();
                properties.insert(property, raw[8 + name_len]);
            } else if name == b"END".as_slice() {
                break;
            }
        }
        properties
    }
}
