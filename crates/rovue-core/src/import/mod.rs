use crate::config::RovueConfig;
use crate::naming::name_override;
use crate::reflection::ReflectionEngine;
use crate::yaml::MetaFile;
use crate::{Result, RovueError};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use serde_yaml::Value as YamlValue;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

const ROVUE_SOURCE_DIR: &str = "src";
const IMPORT_REPORT_FILE: &str = ".rovue-import-report.json";

#[derive(Debug, Clone)]
pub struct RojoImportOptions {
    pub project_path: PathBuf,
    pub output_dir: PathBuf,
    pub dry_run: bool,
    pub allow_lossy: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub status: String,
    pub format: String,
    pub project: PathBuf,
    pub output: PathBuf,
    pub converted_files: usize,
    pub converted_instances: usize,
    pub converted_scripts: usize,
    pub unsupported_files: Vec<ImportIssue>,
    pub warnings: Vec<ImportIssue>,
    pub dry_run: bool,
    pub lossy: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportIssue {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone)]
struct PlannedFile {
    relative_path: PathBuf,
    content: Vec<u8>,
}

#[derive(Debug, Clone)]
struct NodeSpec {
    name: String,
    class_name: String,
    properties: BTreeMap<String, YamlValue>,
    attributes: Option<BTreeMap<String, YamlValue>>,
    tags: Option<Vec<String>>,
    explicit_class: bool,
}

#[derive(Debug, Default)]
struct ImportState {
    files: Vec<PlannedFile>,
    file_paths: BTreeSet<PathBuf>,
    converted_instances: usize,
    converted_scripts: usize,
    unsupported_files: Vec<ImportIssue>,
    unsupported_sources: Vec<PathBuf>,
    warnings: Vec<ImportIssue>,
}

pub fn import_rojo(options: &RojoImportOptions) -> Result<ImportReport> {
    let project_path = normalize_existing_file(&options.project_path)?;
    let output_dir = normalize_output_path(&options.output_dir);

    if project_path == output_dir || project_path.starts_with(&output_dir) {
        return Err(RovueError::Generic(
            "Rojo project and Rovue output must be different paths".to_string(),
        ));
    }

    if output_dir.exists() {
        let mut entries = fs::read_dir(&output_dir)?;
        if entries.next().is_some() {
            return Err(RovueError::Generic(format!(
                "Output directory '{}' already exists and is not empty",
                output_dir.display()
            )));
        }
        return Err(RovueError::Generic(format!(
            "Output directory '{}' already exists; choose a new output path",
            output_dir.display()
        )));
    }

    let content = fs::read_to_string(&project_path)?;
    let project: JsonValue = serde_json::from_str(&content).map_err(|error| {
        RovueError::Generic(format!(
            "Invalid Rojo project JSON '{}': {}",
            project_path.display(),
            error
        ))
    })?;

    let tree = project
        .get("tree")
        .and_then(JsonValue::as_object)
        .ok_or_else(|| {
            RovueError::Generic(format!(
                "Rojo project '{}' does not contain an object-valued 'tree'",
                project_path.display()
            ))
        })?;

    let project_root = project_path.parent().unwrap_or_else(|| Path::new("."));
    let mut state = ImportState::default();
    let mut root_children = Vec::new();

    // The tree root *is* the DataModel (Rojo's default when `$className` is
    // absent), so its `meta.yaml` is never written. A `$path` on the root is
    // still meaningful: it mirrors that directory's children onto the DataModel,
    // which is the "AwesomeLibrary" project shape.
    let tree_class = tree
        .get("$className")
        .and_then(JsonValue::as_str)
        .unwrap_or("DataModel")
        .to_string();
    let mut root_node = NodeSpec {
        name: "game".to_string(),
        class_name: tree_class,
        properties: BTreeMap::new(),
        attributes: None,
        tags: None,
        explicit_class: true,
    };

    if let Some(source_path) = tree.get("$path").and_then(JsonValue::as_str) {
        let source = safe_source_path(project_root, source_path)?;
        if source.is_dir() {
            // The directory is mounted *as* the DataModel, so the instance it
            // describes (an `init.luau` script, for instance) has nowhere to
            // live. Say so instead of writing a `src/init.luau` that would make
            // the whole imported root a `ModuleScript`.
            if crate::script_files::find_init_script(&source).is_some() {
                state.warnings.push(ImportIssue {
                    path: source.clone(),
                    reason: format!(
                        "The root `$path` directory '{}' has its own init script; a DataModel cannot be that script, so only its children were imported",
                        source.display()
                    ),
                });
            }
            import_source_directory(
                &source,
                Path::new(ROVUE_SOURCE_DIR),
                &mut root_node,
                &mut state,
                false,
            )?;
        } else if crate::json_model::is_json_model(&source) {
            // A model file describes a subtree; its root class is ignored
            // because the tree root is the DataModel, but its children still
            // belong under `src/`.
            fill_node(
                project_root,
                &JsonValue::Object(tree.clone()),
                &mut root_node,
                Path::new(ROVUE_SOURCE_DIR),
                &mut state,
                None,
            )?;
        } else {
            state.warnings.push(ImportIssue {
                path: source.clone(),
                reason: format!(
                    "The root `$path` points at '{}', but a DataModel cannot be that file; it was skipped",
                    source.display()
                ),
            });
        }
    }

    for (name, value) in tree {
        if name.starts_with('$') {
            continue;
        }
        root_children.push(name.clone());
        let storage_name = crate::naming::sanitize_storage_name(name, "Folder");
        let node_path = PathBuf::from(ROVUE_SOURCE_DIR).join(&storage_name);
        import_child_node(
            project_root,
            value,
            name,
            &node_path,
            &mut state,
            Some("DataModel"),
        )?;
    }

    if root_children.is_empty() && !tree.contains_key("$path") {
        state.warnings.push(ImportIssue {
            path: project_path.clone(),
            reason: "Rojo tree contains no instance children".to_string(),
        });
    }

    if !state.unsupported_files.is_empty() && !options.allow_lossy {
        return Err(RovueError::Generic(format!(
            "Import would be lossy: {} unsupported file(s). Re-run with --allow-lossy to continue",
            state.unsupported_files.len()
        )));
    }

    if options.allow_lossy {
        for source_file in state.unsupported_sources.clone() {
            let relative_source = source_file.strip_prefix(project_root).map_err(|_| {
                RovueError::Generic(format!(
                    "Unsupported source '{}' is outside the project root",
                    source_file.display()
                ))
            })?;
            add_file(
                &mut state,
                PathBuf::from("unconverted").join(relative_source),
                fs::read(&source_file)?,
            )?;
        }
    }

    let config = RovueConfig {
        // The Rojo project's own name, when it has one; otherwise the imported
        // project is named after its folder like any other Rovue project.
        name: project
            .get("name")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string),
        version: "0.1.0".to_string(),
        // The import writes the tree into `src/`; the project root has to be
        // that directory, otherwise `src` itself becomes an instance and the
        // rebuilt place gains a `src` folder around every service.
        root: PathBuf::from(ROVUE_SOURCE_DIR),
        tree: Some(vec![crate::config::TreeRule {
            name: Some("Rojo imported tree".to_string()),
            ..crate::config::TreeRule::mapped(ROVUE_SOURCE_DIR, "game")
        }]),
        ..RovueConfig::default_project(None)
    };

    let config_content = serde_yaml::to_string(&config)?;
    add_file(
        &mut state,
        PathBuf::from("rovue.yaml"),
        config_content.into_bytes(),
    )?;

    let unsupported = state.unsupported_files.clone();
    let warnings = state.warnings.clone();
    let report = ImportReport {
        status: if options.dry_run {
            "dry-run".to_string()
        } else {
            "success".to_string()
        },
        format: "rojo".to_string(),
        project: project_path.clone(),
        output: output_dir.clone(),
        converted_files: state.files.len(),
        converted_instances: state.converted_instances,
        converted_scripts: state.converted_scripts,
        unsupported_files: unsupported,
        warnings,
        dry_run: options.dry_run,
        lossy: options.allow_lossy && !state.unsupported_files.is_empty(),
    };

    if !options.dry_run {
        write_plan(&output_dir, &state.files, &report)?;
    }

    Ok(report)
}

fn normalize_existing_file(path: &Path) -> Result<PathBuf> {
    if !path.exists() {
        return Err(RovueError::Generic(format!(
            "Rojo project file '{}' does not exist",
            path.display()
        )));
    }
    if !path.is_file() {
        return Err(RovueError::Generic(format!(
            "Rojo project path '{}' is not a file",
            path.display()
        )));
    }
    fs::canonicalize(path).map_err(Into::into)
}

fn normalize_output_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

fn node_from_json(name: &str, value: &JsonValue, relative_path: &Path) -> Result<NodeSpec> {
    let object = value.as_object().ok_or_else(|| {
        RovueError::Generic(format!(
            "Rojo node '{}' must be a JSON object",
            relative_path.display()
        ))
    })?;

    let explicit_class = object.get("$className").is_some();
    let class_name = object
        .get("$className")
        .and_then(JsonValue::as_str)
        .unwrap_or("Folder");
    let class_name = ReflectionEngine::validate_and_canonicalize_class_name(class_name, false)
        .map_err(|error| {
            RovueError::Generic(format!(
                "Invalid Roblox class '{}' at '{}': {}",
                class_name,
                relative_path.display(),
                error
            ))
        })?;

    let mut properties = BTreeMap::new();
    if let Some(property_object) = object.get("$properties").and_then(JsonValue::as_object) {
        for (key, value) in property_object {
            let canonical =
                ReflectionEngine::validate_and_canonicalize_property(&class_name, key, false)
                    .map_err(|error| {
                        RovueError::Generic(format!(
                            "Invalid property '{}' for '{}' at '{}': {}",
                            key,
                            class_name,
                            relative_path.display(),
                            error
                        ))
                    })?;
            properties.insert(canonical, json_to_yaml(value)?);
        }
    }

    let tags = object
        .get("$tags")
        .and_then(JsonValue::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(JsonValue::as_str)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        });

    let attributes = object
        .get("$attributes")
        .and_then(JsonValue::as_object)
        .map(|values| {
            values
                .iter()
                .map(|(key, value)| json_to_yaml(value).map(|value| (key.clone(), value)))
                .collect::<Result<BTreeMap<_, _>>>()
        })
        .transpose()?;

    Ok(NodeSpec {
        name: name.to_string(),
        class_name,
        properties,
        attributes,
        tags,
        explicit_class,
    })
}

fn import_node(
    project_root: &Path,
    value: &JsonValue,
    mut node: NodeSpec,
    relative_path: &Path,
    state: &mut ImportState,
    parent_class: Option<&str>,
) -> Result<()> {
    fill_node(
        project_root,
        value,
        &mut node,
        relative_path,
        state,
        parent_class,
    )?;
    add_meta_file(state, relative_path, &node)?;
    state.converted_instances += 1;
    Ok(())
}

/// Populate a node from one Rojo tree entry, without writing its `meta.yaml`.
///
/// Split out of [`import_node`] so a nested `default.project.json` can reuse
/// the same `$path`/children handling while the caller keeps owning the meta
/// file.
fn fill_node(
    project_root: &Path,
    value: &JsonValue,
    node: &mut NodeSpec,
    relative_path: &Path,
    state: &mut ImportState,
    parent_class: Option<&str>,
) -> Result<()> {
    let object = value.as_object().ok_or_else(|| {
        RovueError::Generic(format!(
            "Rojo node '{}' must be an object",
            relative_path.display()
        ))
    })?;

    if let Some(source_path) = object.get("$path").and_then(JsonValue::as_str) {
        let source = safe_source_path(project_root, source_path)?;
        if source.is_dir() {
            // A directory holding its own `default.project.json` is a nested
            // Rojo project (a Wally package, for instance). Following its tree
            // keeps `Packages/<pkg>` a module container instead of burying the
            // code under `Packages/<pkg>/src`.
            match nested_project_file(&source) {
                Some(nested) => import_nested_project(
                    &nested,
                    &source,
                    relative_path,
                    node,
                    state,
                    parent_class,
                )?,
                None => import_source_directory(&source, relative_path, node, state, true)?,
            }
        } else if source.is_file() {
            let file_name = source
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if crate::json_model::is_json_model(&source) {
                apply_json_model(&source, relative_path, node, state)?;
            } else if let Some(kind) = crate::script_files::init_script_kind(file_name)
                .or_else(|| crate::script_files::sibling_script(file_name).map(|(_, kind)| kind))
            {
                // A `$path` pointing straight at a script describes *this*
                // node, not a child: `{"Util": {"$path": "src/Util.luau"}}` is
                // one `ModuleScript` named `Util`, exactly like Rojo. The tree
                // key also wins over the file stem.
                apply_script_kind(node, kind);
                if let Some(sidecar) = sidecar_for_file(&source) {
                    apply_rojo_meta_file(&sidecar, node, state, relative_path)?;
                }
                add_file(state, relative_path.join("init.luau"), fs::read(&source)?)?;
                state.converted_scripts += 1;
            } else {
                let sidecar = sidecar_for_file(&source);
                import_source_file(&source, relative_path, node, sidecar.as_deref(), state)?;
            }
        } else {
            return Err(RovueError::Generic(format!(
                "Rojo source path '{}' at '{}' does not exist",
                source_path,
                relative_path.display()
            )));
        }
    }

    // Rojo infers a service (or `StarterPlayerScripts`, `StarterCharacterScripts`,
    // `Workspace.Terrain`) from the instance name when the snapshot is still a
    // `Folder` and the project did not name a class itself.
    if !object.contains_key("$className") && node.class_name.eq_ignore_ascii_case("Folder") {
        if let Some(inferred) = infer_class_name(&node.name, parent_class) {
            node.class_name = inferred;
        }
    }

    for (child_name, child_value) in object {
        if child_name.starts_with('$') {
            continue;
        }
        // Roblox names may contain characters a path segment cannot. The
        // directory is a storage key; `meta.yaml` keeps the real name.
        let storage_name = crate::naming::sanitize_storage_name(child_name, "Folder");
        let child_path = relative_path.join(&storage_name);
        import_child_node(
            project_root,
            child_value,
            child_name,
            &child_path,
            state,
            Some(&node.class_name),
        )?;
    }

    Ok(())
}

/// Import one tree child, merging it onto an instance the parent's `$path`
/// already produced when they describe the same node.
///
/// Rojo merges a project node's children over the filesystem snapshot by name.
/// `rovue export rojo` relies on that to pin a child's class (`$className`
/// without `$path`), which is the only way to make Rojo build a `Script` out of
/// the Rovue `init.luau` + `meta.yaml` layout. Without the merge, reimporting a
/// projection would create the child twice.
fn import_child_node(
    project_root: &Path,
    value: &JsonValue,
    name: &str,
    relative_path: &Path,
    state: &mut ImportState,
    parent_class: Option<&str>,
) -> Result<()> {
    let object = value.as_object().ok_or_else(|| {
        RovueError::Generic(format!(
            "Rojo node '{}' must be an object",
            relative_path.display()
        ))
    })?;

    let Some(index) = planned_meta_index(state, relative_path) else {
        let node = node_from_json(name, value, relative_path)?;
        return import_node(
            project_root,
            value,
            node,
            relative_path,
            state,
            parent_class,
        );
    };

    let mut meta = MetaFile::parse(&String::from_utf8_lossy(&state.files[index].content))?;
    let mut class_name = meta.class_name.clone();

    // The parent `$path` already imported this directory. A second `$path` on
    // the override describes the same instance from another source; Rojo would
    // merge two snapshots, which the import cannot reproduce without duplicating
    // files, so keep the parent's snapshot and say so.
    if object.contains_key("$path") {
        state.warnings.push(ImportIssue {
            path: relative_path.to_path_buf(),
            reason: "a tree child with `$path` also exists in its parent's `$path` directory; the parent snapshot wins".to_string(),
        });
    }

    if let Some(explicit) = object.get("$className").and_then(JsonValue::as_str) {
        class_name = ReflectionEngine::validate_and_canonicalize_class_name(explicit, false)
            .map_err(|error| {
                RovueError::Generic(format!(
                    "Invalid Roblox class '{}' at '{}': {}",
                    explicit,
                    relative_path.display(),
                    error
                ))
            })?;
    }

    // Only apply the class after its properties have been validated against it.
    let previous_class = meta.class_name.clone();
    if class_name != previous_class {
        meta.class_name = class_name.clone();
    }

    if let Some(properties) = object.get("$properties").and_then(JsonValue::as_object) {
        for (key, value) in properties {
            let canonical =
                ReflectionEngine::validate_and_canonicalize_property(&class_name, key, false)
                    .map_err(|error| {
                        RovueError::Generic(format!(
                            "Invalid property '{}' for '{}' at '{}': {}",
                            key,
                            class_name,
                            relative_path.display(),
                            error
                        ))
                    })?;
            meta.properties.insert(canonical, json_to_yaml(value)?);
        }
    }

    if let Some(attributes) = object.get("$attributes").and_then(JsonValue::as_object) {
        let mut merged = meta.attributes.take().unwrap_or_default();
        for (key, value) in attributes {
            merged.insert(key.clone(), json_to_yaml(value)?);
        }
        meta.attributes = Some(merged);
    }

    if let Some(tags) = object.get("$tags").and_then(JsonValue::as_array) {
        meta.tags = Some(
            tags.iter()
                .filter_map(JsonValue::as_str)
                .map(ToString::to_string)
                .collect(),
        );
    }

    state.files[index].content = meta.to_string()?.into_bytes();

    for (child_name, child_value) in object {
        if child_name.starts_with('$') {
            continue;
        }
        let storage_name = crate::naming::sanitize_storage_name(child_name, "Folder");
        import_child_node(
            project_root,
            child_value,
            child_name,
            &relative_path.join(&storage_name),
            state,
            Some(&class_name),
        )?;
    }

    Ok(())
}

/// The planned `meta.yaml` for an instance, if the parent's `$path` already
/// produced it.
fn planned_meta_index(state: &ImportState, relative_path: &Path) -> Option<usize> {
    let target = relative_path.join("meta.yaml");
    state
        .files
        .iter()
        .position(|file| file.relative_path == target)
}

/// The class Rojo infers from an instance name and its parent.
///
/// Kept in sync with Rojo's `infer_class_name`: only these three positions use
/// the name as a class.
fn infer_class_name(name: &str, parent_class: Option<&str>) -> Option<String> {
    match parent_class? {
        "DataModel" if ReflectionEngine::is_service_class(name) => Some(name.to_string()),
        "StarterPlayer" if name == "StarterPlayerScripts" || name == "StarterCharacterScripts" => {
            Some(name.to_string())
        }
        "Workspace" if name == "Terrain" => Some(name.to_string()),
        _ => None,
    }
}

fn nested_project_file(dir: &Path) -> Option<PathBuf> {
    let candidate = dir.join("default.project.json");
    candidate.is_file().then_some(candidate)
}

/// Follow a nested `default.project.json` and import its tree at `relative_path`.
fn import_nested_project(
    project_file: &Path,
    project_dir: &Path,
    relative_path: &Path,
    node: &mut NodeSpec,
    state: &mut ImportState,
    parent_class: Option<&str>,
) -> Result<()> {
    let content = fs::read_to_string(project_file)?;
    let project: JsonValue = serde_json::from_str(&content).map_err(|error| {
        RovueError::Generic(format!(
            "Invalid nested Rojo project '{}': {}",
            project_file.display(),
            error
        ))
    })?;

    let tree = project.get("tree").cloned().ok_or_else(|| {
        RovueError::Generic(format!(
            "Nested Rojo project '{}' has no `tree`",
            project_file.display()
        ))
    })?;

    state.warnings.push(ImportIssue {
        path: project_file.to_path_buf(),
        reason: format!(
            "Followed the nested project so '{}' keeps the module path Rojo gives it",
            relative_path.display()
        ),
    });

    fill_node(project_dir, &tree, node, relative_path, state, parent_class)
}

fn import_source_directory(
    source_dir: &Path,
    relative_path: &Path,
    node: &mut NodeSpec,
    state: &mut ImportState,
    include_own_script: bool,
) -> Result<()> {
    let mut entries = fs::read_dir(source_dir)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    let sidecars = rojo_sidecars(&entries);

    // `init.meta.json` describes this directory's own instance.
    if let Some(meta_file) = sidecars.get("init") {
        apply_rojo_meta_file(meta_file, node, state, relative_path)?;
    }

    if include_own_script {
        for entry in &entries {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(kind) = crate::script_files::init_script_kind(&name) {
                apply_script_kind(node, kind);
            }
        }
    }

    for entry in entries {
        let source_path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if is_rovue_project_file(&name) {
            continue;
        }

        if crate::script_files::init_script_kind(&name).is_some() {
            if !include_own_script {
                continue;
            }
            add_file(
                state,
                relative_path.join("init.luau"),
                fs::read(source_path)?,
            )?;
            state.converted_scripts += 1;
        } else if source_path.is_dir() {
            let child_path = relative_path.join(&name);
            let mut child_node = NodeSpec {
                name: name.clone(),
                class_name: "Folder".to_string(),
                properties: BTreeMap::new(),
                attributes: None,
                tags: None,
                explicit_class: false,
            };
            match nested_project_file(&source_path) {
                Some(nested) => {
                    import_nested_project(
                        &nested,
                        &source_path,
                        &child_path,
                        &mut child_node,
                        state,
                        None,
                    )?;
                    add_meta_file(state, &child_path, &child_node)?;
                    state.converted_instances += 1;
                }
                None => {
                    import_node_from_source_directory(&source_path, child_path, child_node, state)?
                }
            }
        } else {
            let sidecar = sidecars.get(script_stem(&name)).map(PathBuf::as_path);
            import_source_file(&source_path, relative_path, node, sidecar, state)?;
        }
    }

    Ok(())
}

fn import_node_from_source_directory(
    source_dir: &Path,
    relative_path: PathBuf,
    mut node: NodeSpec,
    state: &mut ImportState,
) -> Result<()> {
    let mut entries = fs::read_dir(source_dir)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    let sidecars = rojo_sidecars(&entries);

    if let Some(meta_file) = sidecars.get("init") {
        apply_rojo_meta_file(meta_file, &mut node, state, &relative_path)?;
    }

    for entry in &entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(kind) = crate::script_files::init_script_kind(&name) {
            apply_script_kind(&mut node, kind);
        }
    }

    add_meta_file(state, &relative_path, &node)?;
    state.converted_instances += 1;

    for entry in entries {
        let source_path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if is_rovue_project_file(&name) {
            continue;
        }
        if crate::script_files::init_script_kind(&name).is_some() {
            let content = fs::read(&source_path)?;
            add_file(state, relative_path.join("init.luau"), content)?;
            state.converted_scripts += 1;
        } else if source_path.is_dir() {
            let child_path = relative_path.join(&name);
            let mut child_node = NodeSpec {
                name: name.clone(),
                class_name: "Folder".to_string(),
                properties: BTreeMap::new(),
                attributes: None,
                tags: None,
                explicit_class: false,
            };
            match nested_project_file(&source_path) {
                Some(nested) => {
                    import_nested_project(
                        &nested,
                        &source_path,
                        &child_path,
                        &mut child_node,
                        state,
                        None,
                    )?;
                    add_meta_file(state, &child_path, &child_node)?;
                    state.converted_instances += 1;
                }
                None => {
                    import_node_from_source_directory(&source_path, child_path, child_node, state)?
                }
            }
        } else {
            let sidecar = sidecars.get(script_stem(&name)).map(PathBuf::as_path);
            import_source_file(&source_path, &relative_path, &mut node, sidecar, state)?;
        }
    }

    Ok(())
}

/// Files that belong to a Rovue project rather than to a Rojo one.
///
/// `rovue export rojo` only adds `default.project.json` to an existing project;
/// the source directories keep their `meta.yaml` files. Reimporting that
/// projection must ignore them instead of copying them to `unconverted/`.
fn is_rovue_project_file(name: &str) -> bool {
    name == "meta.yaml"
        || name == "rovue.yaml"
        || name == "default.project.json"
        || name.ends_with(".meta.json")
}

/// `Foo.meta.json`, `init.meta.json` and friends, keyed by the instance they
/// describe. Rojo names them after the file or directory they sit next to.
fn rojo_sidecars(entries: &[fs::DirEntry]) -> BTreeMap<String, PathBuf> {
    entries
        .iter()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let stem = name.strip_suffix(".meta.json")?;
            (!stem.is_empty()).then(|| (stem.to_string(), entry.path()))
        })
        .collect()
}

/// The instance name a script file produces, used to find its sidecar.
fn script_stem(name: &str) -> &str {
    crate::script_files::sibling_script(name)
        .map(|(stem, _)| stem)
        .unwrap_or(name)
}

/// Copy a `*.model.json` onto `node` and its children into directories.
///
/// A model file describes a whole subtree, so the node that mounts it keeps
/// the name the Rojo tree gives it while taking the file's class, properties,
/// attributes and children. Rojo applies the tree's `$properties` after the
/// file snapshot, so those override the model's values.
fn apply_json_model(
    model_path: &Path,
    relative_path: &Path,
    node: &mut NodeSpec,
    state: &mut ImportState,
) -> Result<()> {
    let model = crate::json_model::read_json_model(model_path)?;
    apply_json_model_node(&model, node);
    import_json_model_children(&model, relative_path, state)
}

fn apply_json_model_node(model: &crate::json_model::JsonModelNode, node: &mut NodeSpec) {
    if !node.explicit_class {
        node.class_name = model.class_name.clone();
    }

    let mut properties = model.properties.clone();
    properties.extend(std::mem::take(&mut node.properties));
    node.properties = properties;

    if !model.attributes.is_empty() {
        let mut attributes = node.attributes.take().unwrap_or_default();
        for (key, value) in &model.attributes {
            attributes.insert(key.clone(), value.clone());
        }
        node.attributes = Some(attributes);
    }
}

fn import_json_model_children(
    model: &crate::json_model::JsonModelNode,
    relative_path: &Path,
    state: &mut ImportState,
) -> Result<()> {
    // Two children may share a Roblox name inside a model. Directories cannot,
    // so the names are made unique and the real name is kept in `meta.yaml`.
    let mut used = HashSet::new();
    for child in &model.children {
        let name = child.effective_name().to_string();
        let storage_name = unique_model_name(&name, &child.class_name, &mut used);
        let child_path = relative_path.join(&storage_name);
        let mut child_node = NodeSpec {
            name,
            class_name: "Folder".to_string(),
            properties: BTreeMap::new(),
            attributes: None,
            tags: None,
            explicit_class: false,
        };
        apply_json_model_node(child, &mut child_node);
        add_meta_file(state, &child_path, &child_node)?;
        state.converted_instances += 1;
        import_json_model_children(child, &child_path, state)?;
    }
    Ok(())
}

/// Allocate a directory name for a model child whose Roblox name may repeat.
///
/// The first copy keeps `Handle`; the next becomes `Handle-1`, matching the
/// symmetric names [`crate::naming::normalize_siblings`] gives on disk.
fn unique_model_name(raw_name: &str, fallback: &str, used: &mut HashSet<String>) -> String {
    let base = crate::naming::sanitize_storage_name(raw_name, fallback);
    let mut name = base.clone();
    let mut suffix = 1;
    while !used.insert(name.to_lowercase()) {
        name = format!("{base}-{suffix}");
        suffix += 1;
    }
    name
}

/// A `$path` pointing straight at a file still has a sidecar next to it.
fn sidecar_for_file(source: &Path) -> Option<PathBuf> {
    let name = source.file_name()?.to_str()?;
    let stem = if crate::script_files::init_script_kind(name).is_some() {
        "init".to_string()
    } else {
        crate::script_files::sibling_script(name)
            .map(|(stem, _)| stem.to_string())
            .unwrap_or_else(|| {
                name.rsplit_once('.')
                    .map(|(stem, _)| stem.to_string())
                    .unwrap_or_else(|| name.to_string())
            })
    };
    let candidate = source.with_file_name(format!("{stem}.meta.json"));
    candidate.is_file().then_some(candidate)
}

/// Apply the class (and plugin `RunContext`) implied by a script file name.
fn apply_script_kind(node: &mut NodeSpec, kind: crate::script_files::ScriptKind) {
    if !node.explicit_class {
        node.class_name = kind.class_name().to_string();
    }
    if let Some(context) = kind.run_context() {
        if node.class_name.eq_ignore_ascii_case("Script") {
            node.properties
                .entry("RunContext".to_string())
                .or_insert_with(|| YamlValue::String(context.to_string()));
        }
    }
}

fn import_source_file(
    source_file: &Path,
    parent_relative_path: &Path,
    parent: &mut NodeSpec,
    sidecar: Option<&Path>,
    state: &mut ImportState,
) -> Result<()> {
    let name = source_file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();

    // `rovue export rojo` writes a projection next to a Rovue project that
    // still holds its `meta.yaml`/`rovue.yaml` files. Those describe the very
    // instances this import is rebuilding, so they are not unsupported Rojo
    // assets: skipping them makes a projection round-trip losslessly.
    if is_rovue_project_file(name) {
        return Ok(());
    }

    if crate::json_model::is_json_model(source_file) {
        // A model file next to its siblings is an instance named after the
        // file, exactly like `rovue build` reads it.
        let instance_name = crate::json_model::instance_name(source_file);
        let child_path = parent_relative_path.join(&instance_name);
        let mut child = NodeSpec {
            name: instance_name.clone(),
            class_name: "Folder".to_string(),
            properties: BTreeMap::new(),
            attributes: None,
            tags: None,
            explicit_class: false,
        };
        apply_json_model(source_file, &child_path, &mut child, state)?;
        add_meta_file(state, &child_path, &child)?;
        state.converted_instances += 1;
        return Ok(());
    }

    if let Some(kind) = crate::script_files::init_script_kind(name) {
        apply_script_kind(parent, kind);
        add_file(
            state,
            parent_relative_path.join("init.luau"),
            fs::read(source_file)?,
        )?;
        state.converted_scripts += 1;
        return Ok(());
    }

    if let Some((instance_name, kind)) = crate::script_files::sibling_script(name) {
        let child_path = parent_relative_path.join(instance_name);
        let mut child = NodeSpec {
            name: instance_name.to_string(),
            class_name: kind.class_name().to_string(),
            properties: BTreeMap::new(),
            attributes: None,
            tags: None,
            explicit_class: true,
        };
        if let Some(context) = kind.run_context() {
            child.properties.insert(
                "RunContext".to_string(),
                YamlValue::String(context.to_string()),
            );
        }
        // A sidecar sits next to the script and may refine the class or add
        // properties (`Foo.meta.json` for `Foo.luau`).
        if let Some(sidecar) = sidecar {
            apply_rojo_meta_file(sidecar, &mut child, state, &child_path)?;
        }
        add_meta_file(state, &child_path, &child)?;
        add_file(state, child_path.join("init.luau"), fs::read(source_file)?)?;
        state.converted_instances += 1;
        state.converted_scripts += 1;
        return Ok(());
    }

    state.unsupported_files.push(ImportIssue {
        path: source_file.to_path_buf(),
        reason: format!(
            "File type '{}' is outside the initial Rovue import subset",
            name
        ),
    });
    state.unsupported_sources.push(source_file.to_path_buf());
    Ok(())
}

fn apply_rojo_meta_file(
    path: &Path,
    node: &mut NodeSpec,
    state: &mut ImportState,
    relative_path: &Path,
) -> Result<()> {
    let content = fs::read_to_string(path)?;
    let value: JsonValue = serde_json::from_str(&content).map_err(|error| {
        RovueError::Generic(format!(
            "Invalid Rojo meta file '{}': {}",
            path.display(),
            error
        ))
    })?;

    if let Some(class_name) = value.get("className").and_then(JsonValue::as_str) {
        node.class_name = ReflectionEngine::validate_and_canonicalize_class_name(class_name, false)
            .map_err(|error| RovueError::Generic(error.to_string()))?;
        node.explicit_class = true;
    }
    if let Some(properties) = value.get("properties").and_then(JsonValue::as_object) {
        for (key, value) in properties {
            let canonical =
                ReflectionEngine::validate_and_canonicalize_property(&node.class_name, key, false)?;
            node.properties.insert(canonical, json_to_yaml(value)?);
        }
    }
    // A `*.meta.json` sidecar keeps attributes at the top level (`attributes`),
    // unlike a project tree node, which uses `$attributes`.
    if let Some(attributes) = value.get("attributes").and_then(JsonValue::as_object) {
        let mut merged = node.attributes.take().unwrap_or_default();
        for (key, value) in attributes {
            merged.insert(key.clone(), json_to_yaml(value)?);
        }
        node.attributes = Some(merged);
    }
    if value.get("ignoreUnknownInstances").is_some() {
        state.warnings.push(ImportIssue {
            path: relative_path.to_path_buf(),
            reason: "Rojo ignoreUnknownInstances has no direct Rovue equivalent".to_string(),
        });
    }
    Ok(())
}

fn add_meta_file(state: &mut ImportState, relative_path: &Path, node: &NodeSpec) -> Result<()> {
    let directory_name = relative_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let meta = MetaFile {
        class_name: node.class_name.clone(),
        // Duplicate siblings live in `Foo`/`Foo-1` but keep the Roblox name in
        // their meta, which is also how `import model` stores them.
        name: name_override(&node.name, &directory_name),
        properties: node.properties.clone(),
        attributes: node.attributes.clone(),
        tags: node.tags.clone(),
    };
    add_file(
        state,
        relative_path.join("meta.yaml"),
        meta.to_string()?.into_bytes(),
    )
}

fn add_file(state: &mut ImportState, relative_path: PathBuf, content: Vec<u8>) -> Result<()> {
    if relative_path.is_absolute()
        || relative_path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(RovueError::Generic(format!(
            "Importer produced an unsafe relative path '{}'",
            relative_path.display()
        )));
    }
    if !state.file_paths.insert(relative_path.clone()) {
        return Err(RovueError::Generic(format!(
            "Importer produced duplicate output path '{}'",
            relative_path.display()
        )));
    }
    state.files.push(PlannedFile {
        relative_path,
        content,
    });
    Ok(())
}

fn write_plan(output_dir: &Path, files: &[PlannedFile], report: &ImportReport) -> Result<()> {
    let parent = output_dir.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let staging = parent.join(format!(".rovue-import-{}", Uuid::new_v4()));
    fs::create_dir(&staging)?;

    let result = (|| {
        for file in files {
            let destination = staging.join(&file.relative_path);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(destination, &file.content)?;
        }

        let report_path = staging.join(IMPORT_REPORT_FILE);
        fs::write(report_path, serde_json::to_vec_pretty(report)?)?;
        fs::rename(&staging, output_dir)?;
        Ok::<(), RovueError>(())
    })();

    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn safe_source_path(project_root: &Path, source_path: &str) -> Result<PathBuf> {
    let source = Path::new(source_path);
    if source.is_absolute()
        || source
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(RovueError::Generic(format!(
            "Rojo source path '{}' is absolute or escapes the project root",
            source_path
        )));
    }

    let candidate = project_root.join(source);
    let canonical_root = fs::canonicalize(project_root)?;
    let canonical_candidate = fs::canonicalize(&candidate).map_err(|error| {
        RovueError::Generic(format!(
            "Rojo source path '{}' cannot be resolved: {}",
            source_path, error
        ))
    })?;
    if !canonical_candidate.starts_with(&canonical_root) {
        return Err(RovueError::Generic(format!(
            "Rojo source path '{}' escapes the project root",
            source_path
        )));
    }
    Ok(canonical_candidate)
}

fn json_to_yaml(value: &JsonValue) -> Result<YamlValue> {
    serde_yaml::to_value(value).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn imports_basic_rojo_tree_without_touching_source() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{
                "name": "Demo",
                "tree": {
                    "ReplicatedStorage": {
                        "$className": "ReplicatedStorage",
                        "$path": "src"
                    }
                }
            }"#,
        )
        .unwrap();
        fs::write(root.path().join("src/hello.server.lua"), "print('hi')").unwrap();
        let output = root.path().join("out");

        let report = import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .unwrap();

        assert_eq!(report.status, "success");
        assert!(output.join("rovue.yaml").exists());
        assert!(output
            .join("src/ReplicatedStorage/hello/meta.yaml")
            .exists());
        assert!(output
            .join("src/ReplicatedStorage/hello/init.luau")
            .exists());
        let config = RovueConfig::load_from_dir(&output).unwrap();
        assert_eq!(config.root, PathBuf::from("src"));
        assert_eq!(config.effective_tree_rules()[0].src, PathBuf::from("src"));
        assert_eq!(config.effective_tree_rules()[0].target, "game");
        assert!(root.path().join("default.project.json").exists());
    }

    #[test]
    fn dry_run_does_not_create_output() {
        let root = tempdir().unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"tree":{"Folder":{"$className":"Folder"}}}"#,
        )
        .unwrap();
        let output = root.path().join("out");

        let report = import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: true,
            allow_lossy: false,
        })
        .unwrap();

        assert_eq!(report.status, "dry-run");
        assert!(!output.exists());
    }

    #[test]
    fn rejects_unsupported_files_without_explicit_lossy_mode() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"tree":{"Folder":{"$path":"src"}}}"#,
        )
        .unwrap();
        fs::write(root.path().join("src/data.bin"), [1_u8, 2, 3]).unwrap();

        let error = import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: root.path().join("out"),
            dry_run: false,
            allow_lossy: false,
        })
        .unwrap_err();

        assert!(error.to_string().contains("unsupported file"));
    }

    #[test]
    fn allow_lossy_preserves_unsupported_files_in_reported_area() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"tree":{"Folder":{"$path":"src"}}}"#,
        )
        .unwrap();
        fs::write(root.path().join("src/data.bin"), [1_u8, 2, 3]).unwrap();
        let output = root.path().join("out");

        let report = import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: true,
        })
        .unwrap();

        assert!(report.lossy);
        assert_eq!(
            fs::read(output.join("unconverted/src/data.bin")).unwrap(),
            [1, 2, 3]
        );
    }

    #[test]
    fn imports_init_server_script_as_script_instance() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"tree":{"ServerScriptService":{"$path":"src"}}}"#,
        )
        .unwrap();
        fs::write(root.path().join("src/init.server.lua"), "print('server')").unwrap();
        let output = root.path().join("out");

        import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .unwrap();

        let meta = fs::read_to_string(output.join("src/ServerScriptService/meta.yaml")).unwrap();
        assert!(meta.contains("ClassName: Script"));
        assert_eq!(
            fs::read_to_string(output.join("src/ServerScriptService/init.luau")).unwrap(),
            "print('server')"
        );
    }

    #[test]
    fn a_wally_package_keeps_its_module_path() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("Packages/GoodSignal/src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{
                "name": "Game",
                "tree": {
                    "ReplicatedStorage": { "$path": "Packages" }
                }
            }"#,
        )
        .unwrap();
        fs::write(
            root.path().join("Packages/GoodSignal/default.project.json"),
            r#"{ "name": "GoodSignal", "tree": { "$path": "src" } }"#,
        )
        .unwrap();
        fs::write(
            root.path().join("Packages/GoodSignal/src/init.lua"),
            "return {}",
        )
        .unwrap();
        fs::write(
            root.path().join("Packages/GoodSignal/src/Extra.lua"),
            "return {}",
        )
        .unwrap();

        let output = root.path().join("out");
        import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .unwrap();

        // `Packages.GoodSignal`, not `Packages.GoodSignal.src.GoodSignal`.
        let package = output.join("src/ReplicatedStorage/GoodSignal");
        assert!(package.join("meta.yaml").exists());
        assert!(package.join("init.luau").exists());
        assert!(package.join("Extra/meta.yaml").exists());
        assert!(!package.join("src").exists());
    }

    #[test]
    fn a_plugin_script_becomes_a_script_with_the_plugin_context() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"tree":{"ServerScriptService":{"$path":"src"}}}"#,
        )
        .unwrap();
        fs::write(root.path().join("src/init.plugin.luau"), "return nil").unwrap();
        let output = root.path().join("out");

        import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .unwrap();

        let meta = fs::read_to_string(output.join("src/ServerScriptService/meta.yaml")).unwrap();
        assert!(meta.contains("ClassName: Script"), "{meta}");
        assert!(meta.contains("RunContext: Plugin"), "{meta}");
        assert_eq!(
            fs::read_to_string(output.join("src/ServerScriptService/init.luau")).unwrap(),
            "return nil"
        );
    }

    #[test]
    fn a_luau_init_script_sets_the_class_like_the_lua_one() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"tree":{"ServerScriptService":{"$path":"src"}}}"#,
        )
        .unwrap();
        fs::write(root.path().join("src/init.server.luau"), "print('server')").unwrap();
        let output = root.path().join("out");

        import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .unwrap();

        let meta = fs::read_to_string(output.join("src/ServerScriptService/meta.yaml")).unwrap();
        assert!(meta.contains("ClassName: Script"), "{meta}");
    }

    #[test]
    fn a_per_file_meta_sidecar_refines_the_script_it_belongs_to() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"tree":{"ReplicatedStorage":{"$path":"src"}}}"#,
        )
        .unwrap();
        fs::write(root.path().join("src/Util.luau"), "return {}").unwrap();
        fs::write(
            root.path().join("src/Util.meta.json"),
            r#"{ "properties": { "Archivable": false }, "attributes": { "Rarity": "Rare" } }"#,
        )
        .unwrap();
        let output = root.path().join("out");

        let report = import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .expect("a sidecar is not a lossy file any more");

        assert!(report.unsupported_files.is_empty());
        let meta = fs::read_to_string(output.join("src/ReplicatedStorage/Util/meta.yaml")).unwrap();
        assert!(meta.contains("ClassName: ModuleScript"), "{meta}");
        assert!(meta.contains("Archivable: false"), "{meta}");
        assert!(meta.contains("Rarity: Rare"), "{meta}");
    }

    #[test]
    fn a_json_model_file_becomes_a_child_instance_named_after_the_file() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"tree":{"ReplicatedStorage":{"$path":"src"}}}"#,
        )
        .unwrap();
        fs::write(
            root.path().join("src/Widget.model.json"),
            r#"{
              "ClassName": "Part",
              "Properties": { "Size": [4, 2, 1] },
              "attributes": { "Rarity": "Rare" },
              "Children": [
                { "Name": "Handle", "ClassName": "Part" }
              ]
            }"#,
        )
        .unwrap();
        let output = root.path().join("out");

        let report = import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .expect("a json model is a supported source asset");

        assert!(report.unsupported_files.is_empty());
        let meta =
            fs::read_to_string(output.join("src/ReplicatedStorage/Widget/meta.yaml")).unwrap();
        assert!(meta.contains("ClassName: Part"), "{meta}");
        assert!(meta.contains("Rarity: Rare"), "{meta}");
        let handle =
            fs::read_to_string(output.join("src/ReplicatedStorage/Widget/Handle/meta.yaml"))
                .unwrap();
        assert!(handle.contains("ClassName: Part"), "{handle}");
    }

    #[test]
    fn a_path_pointing_at_a_json_model_keeps_the_tree_name() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("assets")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"tree":{"ReplicatedStorage":{"Mounted":{"$path":"assets/Widget.model.json"}}}}"#,
        )
        .unwrap();
        fs::write(
            root.path().join("assets/Widget.model.json"),
            r#"{
              "ClassName": "Model",
              "Children": [
                { "Name": "Handle", "ClassName": "Part" }
              ]
            }"#,
        )
        .unwrap();
        let output = root.path().join("out");

        import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .expect("a `$path` model is imported");

        // The tree key wins over the file name, exactly like a script `$path`.
        let meta =
            fs::read_to_string(output.join("src/ReplicatedStorage/Mounted/meta.yaml")).unwrap();
        assert!(meta.contains("ClassName: Model"), "{meta}");
        assert!(output
            .join("src/ReplicatedStorage/Mounted/Handle/meta.yaml")
            .is_file());
        assert!(!output.join("src/ReplicatedStorage/Widget").exists());
    }

    #[test]
    fn a_service_name_alone_is_enough_to_infer_the_class() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("src/rs/Shared")).unwrap();
        fs::create_dir_all(root.path().join("src/sp")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{
              "name": "Services",
              "tree": {
                "ReplicatedStorage": { "$path": "src/rs" },
                "StarterPlayer": {
                  "StarterPlayerScripts": { "$path": "src/sp" }
                },
                "Workspace": {
                  "Camera": { "$className": "Camera" }
                }
              }
            }"#,
        )
        .unwrap();
        let output = root.path().join("out");

        import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .expect("services are inferred by name");

        // Rojo treats a DataModel child named after a service class as that
        // service; without inference the mount would be a Folder.
        let storage = fs::read_to_string(output.join("src/ReplicatedStorage/meta.yaml")).unwrap();
        assert!(
            storage.contains("ClassName: ReplicatedStorage"),
            "{storage}"
        );
        let scripts =
            fs::read_to_string(output.join("src/StarterPlayer/StarterPlayerScripts/meta.yaml"))
                .unwrap();
        assert!(
            scripts.contains("ClassName: StarterPlayerScripts"),
            "{scripts}"
        );
        let camera = fs::read_to_string(output.join("src/Workspace/Camera/meta.yaml")).unwrap();
        assert!(camera.contains("ClassName: Camera"), "{camera}");
    }

    #[test]
    fn a_path_pointing_at_a_script_is_the_node_itself() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("src/Shared")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{
              "tree": {
                "ReplicatedStorage": {
                  "$className": "ReplicatedStorage",
                  "Shared": {
                    "$className": "Folder",
                    "Utility": { "$path": "src/Shared/Util.luau" },
                    "Entry": { "$path": "src/Shared/Main.server.luau" }
                  }
                }
              }
            }"#,
        )
        .unwrap();
        fs::write(root.path().join("src/Shared/Util.luau"), "return 1\n").unwrap();
        fs::write(
            root.path().join("src/Shared/Main.server.luau"),
            "print(1)\n",
        )
        .unwrap();
        let output = root.path().join("out");

        import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .expect("file paths describe their node");

        // One instance per tree key, not a Folder wrapping the file's stem.
        let utility =
            fs::read_to_string(output.join("src/ReplicatedStorage/Shared/Utility/meta.yaml"))
                .unwrap();
        assert!(utility.contains("ClassName: ModuleScript"), "{utility}");
        assert_eq!(
            fs::read_to_string(output.join("src/ReplicatedStorage/Shared/Utility/init.luau"))
                .unwrap(),
            "return 1\n"
        );
        assert!(!output
            .join("src/ReplicatedStorage/Shared/Utility/Util")
            .exists());

        let entry = fs::read_to_string(output.join("src/ReplicatedStorage/Shared/Entry/meta.yaml"))
            .unwrap();
        assert!(entry.contains("ClassName: Script"), "{entry}");
        assert_eq!(
            fs::read_to_string(output.join("src/ReplicatedStorage/Shared/Entry/init.luau"))
                .unwrap(),
            "print(1)\n"
        );
    }

    #[test]
    fn duplicate_names_inside_a_model_keep_their_roblox_name() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"tree":{"ReplicatedStorage":{"$path":"src"}}}"#,
        )
        .unwrap();
        fs::write(
            root.path().join("src/Twins.model.json"),
            r#"{
              "ClassName": "Folder",
              "Children": [
                { "Name": "Handle", "ClassName": "Part" },
                { "Name": "Handle", "ClassName": "MeshPart" }
              ]
            }"#,
        )
        .unwrap();
        let output = root.path().join("out");

        import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .expect("duplicate model children are storage-aliased");

        let first = fs::read_to_string(output.join("src/ReplicatedStorage/Twins/Handle/meta.yaml"))
            .unwrap();
        assert!(first.contains("ClassName: Part"), "{first}");
        // The first copy keeps the directory name, so it needs no override.
        assert!(!first.contains("Name: Handle"), "{first}");
        let second =
            fs::read_to_string(output.join("src/ReplicatedStorage/Twins/Handle-1/meta.yaml"))
                .unwrap();
        assert!(second.contains("ClassName: MeshPart"), "{second}");
        assert!(second.contains("Name: Handle"), "{second}");
    }

    #[test]
    fn a_path_on_the_tree_root_mirrors_the_directory_into_src() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("lib/Shared")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{"name":"Library","tree":{"$path":"lib"}}"#,
        )
        .unwrap();
        fs::write(root.path().join("lib/Shared/init.luau"), "return {}\n").unwrap();
        let output = root.path().join("out");

        let report = import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .expect("a root `$path` is imported");

        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let shared = fs::read_to_string(output.join("src/Shared/meta.yaml")).unwrap();
        assert!(shared.contains("ClassName: ModuleScript"), "{shared}");
        assert!(
            !output.join("src/meta.yaml").exists(),
            "the DataModel is not a directory"
        );
    }

    #[test]
    fn reimporting_a_rovue_generated_projection_is_not_lossy() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("src/ReplicatedStorage/Shared/Util")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{
              "name": "Projection",
              "tree": {
                "$className": "DataModel",
                "ReplicatedStorage": {
                  "$className": "ReplicatedStorage",
                  "Shared": { "$path": "src/ReplicatedStorage/Shared" }
                }
              }
            }"#,
        )
        .unwrap();
        // What `rovue export rojo` leaves on disk: the Rovue tree plus the
        // projection. `meta.yaml` is the source of truth, not a Rojo asset.
        fs::write(
            root.path().join("src/ReplicatedStorage/Shared/meta.yaml"),
            "ClassName: Folder\n",
        )
        .unwrap();
        fs::write(
            root.path()
                .join("src/ReplicatedStorage/Shared/Util/meta.yaml"),
            "ClassName: ModuleScript\n",
        )
        .unwrap();
        fs::write(
            root.path()
                .join("src/ReplicatedStorage/Shared/Util/init.luau"),
            "return {}\n",
        )
        .unwrap();
        let output = root.path().join("out");

        let report = import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .expect("a projection reimports without --allow-lossy");

        assert!(
            report.unsupported_files.is_empty(),
            "{:?}",
            report.unsupported_files
        );
        assert!(output
            .join("src/ReplicatedStorage/Shared/Util/meta.yaml")
            .is_file());
        assert_eq!(
            fs::read_to_string(output.join("src/ReplicatedStorage/Shared/Util/init.luau")).unwrap(),
            "return {}\n"
        );
    }

    #[test]
    fn a_project_child_override_refines_the_path_snapshot() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("src/Shared/Hud")).unwrap();
        fs::create_dir_all(root.path().join("src/Shared/Main")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{
              "tree": {
                "ReplicatedStorage": {
                  "Shared": {
                    "$path": "src/Shared",
                    "Hud": { "$className": "LocalScript" },
                    "Main": {
                      "$className": "Script",
                      "$properties": { "Disabled": true }
                    }
                  }
                }
              }
            }"#,
        )
        .unwrap();
        fs::write(
            root.path().join("src/Shared/Hud/meta.yaml"),
            "ClassName: ModuleScript\n",
        )
        .unwrap();
        fs::write(root.path().join("src/Shared/Hud/init.luau"), "print(1)\n").unwrap();
        fs::write(
            root.path().join("src/Shared/Main/meta.yaml"),
            "ClassName: ModuleScript\n",
        )
        .unwrap();
        fs::write(root.path().join("src/Shared/Main/init.luau"), "print(2)\n").unwrap();
        let output = root.path().join("out");

        import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .expect("project children merge over the `$path` snapshot");

        // Rojo's project children override the snapshot's class instead of
        // creating a second instance with that name.
        let hud =
            fs::read_to_string(output.join("src/ReplicatedStorage/Shared/Hud/meta.yaml")).unwrap();
        assert!(hud.contains("ClassName: LocalScript"), "{hud}");
        assert_eq!(
            fs::read_to_string(output.join("src/ReplicatedStorage/Shared/Hud/init.luau")).unwrap(),
            "print(1)\n"
        );

        let main =
            fs::read_to_string(output.join("src/ReplicatedStorage/Shared/Main/meta.yaml")).unwrap();
        assert!(main.contains("ClassName: Script"), "{main}");
        assert!(main.contains("Disabled: true"), "{main}");
    }

    #[test]
    fn instance_names_that_cannot_be_paths_keep_their_roblox_name() {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("default.project.json"),
            r#"{
              "tree": {
                "ReplicatedStorage": {
                  "Bad/Name": { "$className": "Part" },
                  "Colon:Name": { "$className": "Folder" },
                  "CON": { "$className": "Folder" },
                  "Tagged": {
                    "$className": "Part",
                    "$attributes": { "Rarity": "Rare" }
                  }
                }
              }
            }"#,
        )
        .unwrap();
        let output = root.path().join("out");

        import_rojo(&RojoImportOptions {
            project_path: root.path().join("default.project.json"),
            output_dir: output.clone(),
            dry_run: false,
            allow_lossy: false,
        })
        .expect("unsafe names are stored under safe directory names");

        for (directory, name) in [
            ("Bad_Name", "Bad/Name"),
            ("Colon_Name", "Colon:Name"),
            ("CON_", "CON"),
        ] {
            let meta = fs::read_to_string(
                output.join(format!("src/ReplicatedStorage/{directory}/meta.yaml")),
            )
            .unwrap_or_else(|_| panic!("missing meta for {directory}"));
            assert!(meta.contains(&format!("Name: {name}")), "{meta}");
        }

        let tagged =
            fs::read_to_string(output.join("src/ReplicatedStorage/Tagged/meta.yaml")).unwrap();
        assert!(tagged.contains("Rarity: Rare"), "{tagged}");
    }
}
