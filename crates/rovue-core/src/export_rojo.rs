use crate::config::{normalize_roblox_path, RovueConfig};
use crate::yaml::MetaFile;
use crate::Result;
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// The value of a `default.project.json` produced from a Rovue project.
pub struct RojoExport {
    pub project: Value,
    /// Things the Rojo project format cannot express, reported instead of
    /// silently dropped.
    pub warnings: Vec<String>,
}

/// Writes a Rojo project file that points at the same directories Rovue syncs.
///
/// This is a *projection*: Rovue stays the source of truth, the generated file
/// exists so tools that only speak Rojo (roblox-ts, `wally publish`, editors)
/// can read the project's layout. It is regenerated on demand and belongs in
/// `.gitignore`.
pub struct RojoProjectExporter;

impl RojoProjectExporter {
    pub fn export(config: &RovueConfig, project_dir: &Path) -> Result<RojoExport> {
        let mut warnings = Vec::new();
        let mut tree = Map::new();
        tree.insert(
            "$className".to_string(),
            Value::String("DataModel".to_string()),
        );

        if config.tree.is_some() {
            for rule in config.effective_tree_rules() {
                // A rule excluded from sync points at nothing Studio can reach.
                if rule.ignore.is_excluded() {
                    continue;
                }

                let dir = project_dir.join(&rule.src);
                if !dir.is_dir() {
                    warnings.push(format!(
                        "tree rule '{}' -> '{}' has no source directory; skipped",
                        rule.src.display(),
                        rule.target
                    ));
                    continue;
                }

                let segments = target_segments(&rule.target);
                if segments.is_empty() {
                    // `target: game` mirrors the DataModel: every child
                    // directory is a mount of its own.
                    for child in sorted_child_dirs(&dir) {
                        let name = file_name(&child);
                        let relative = relative_path_string(&child, project_dir);
                        mount(&mut tree, &[name.clone()], &relative, &child, &mut warnings);
                    }
                } else {
                    let relative = relative_path_string(&dir, project_dir);
                    mount(&mut tree, &segments, &relative, &dir, &mut warnings);
                }
            }
        } else {
            let root = project_dir.join(&config.root);
            for child in sorted_child_dirs(&root) {
                let name = file_name(&child);
                let relative = relative_path_string(&child, project_dir);
                mount(&mut tree, &[name.clone()], &relative, &child, &mut warnings);
            }
        }

        let mut project = Map::new();
        project.insert(
            "name".to_string(),
            Value::String(config.project_name(project_dir)),
        );
        project.insert(
            "servePort".to_string(),
            Value::Number(serde_json::Number::from(config.port)),
        );
        if config.place_id != 0 {
            project.insert(
                "servePlaceIds".to_string(),
                Value::Array(vec![Value::Number(serde_json::Number::from(
                    config.place_id,
                ))]),
            );
        }
        project.insert("tree".to_string(), Value::Object(tree));

        Ok(RojoExport {
            project: Value::Object(project),
            warnings,
        })
    }

    pub fn to_json_string(export: &RojoExport, pretty: bool) -> Result<String> {
        Ok(if pretty {
            serde_json::to_string_pretty(&export.project)?
        } else {
            serde_json::to_string(&export.project)?
        })
    }
}

fn target_segments(target: &str) -> Vec<String> {
    let normalized = normalize_roblox_path(target);
    if normalized.is_empty()
        || normalized.eq_ignore_ascii_case("game")
        || normalized.eq_ignore_ascii_case("DataModel")
    {
        return Vec::new();
    }
    normalized
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect()
}

/// Walk (and create) the containers leading to `segments`, then attach a
/// `$path` mount at the last one.
fn mount(
    tree: &mut Map<String, Value>,
    segments: &[String],
    relative: &str,
    dir: &Path,
    warnings: &mut Vec<String>,
) {
    let (last, parents) = match segments.split_last() {
        Some(split) => split,
        None => return,
    };

    let parent = ensure_containers(tree, parents);
    let entry = parent
        .entry(last.clone())
        .or_insert_with(|| Value::Object(Map::new()));

    // Two rules may mount into the same container; keep the first `$path` so
    // the output is deterministic and the conflict is visible in the warnings.
    let object = match entry.as_object_mut() {
        Some(object) => object,
        None => return,
    };
    if object.contains_key("$path") {
        warnings.push(format!(
            "two tree rules mount at '{}'; keeping '{}'",
            segments.join("."),
            object["$path"].as_str().unwrap_or("?")
        ));
        return;
    }

    object.insert("$path".to_string(), Value::String(relative.to_string()));

    if let Some(class_name) = explicit_class_name(dir) {
        object.insert("$className".to_string(), Value::String(class_name));
    }

    if let Some(run_context) = explicit_run_context(dir) {
        let mut properties = Map::new();
        properties.insert("RunContext".to_string(), run_context);
        object.insert("$properties".to_string(), Value::Object(properties));
    }

    if let Ok(meta) = MetaFile::load_from_file(&dir.join("meta.yaml")) {
        if let Some(name) = meta.name.as_deref().map(str::trim) {
            if !name.is_empty() && name != last {
                warnings.push(format!(
                    "'{}' is named '{}' on disk but Rojo mounts it as '{}' (the rule target wins)",
                    relative, name, last
                ));
            }
        }
    }
}

/// Rojo infers the class of a `$path` directory from the files it holds. Only a
/// class Rovue stores explicitly and Rojo would guess differently needs to be
/// written out.
fn explicit_class_name(dir: &Path) -> Option<String> {
    let meta = MetaFile::load_from_file(&dir.join("meta.yaml")).ok()?;
    let inferred = inferred_class_name(dir);
    if meta.class_name.eq_ignore_ascii_case(inferred) {
        None
    } else {
        Some(meta.class_name)
    }
}

fn inferred_class_name(dir: &Path) -> &'static str {
    crate::script_files::find_init_script(dir)
        .map(|(_, kind)| kind.class_name())
        .unwrap_or("Folder")
}

/// `RunContext` is a property, not a class: Rojo only knows it from an
/// `init.plugin.luau` file name. A project that stores the plugin entry point as
/// `init.luau` (the Rovue canonical layout) has to say so explicitly or Rojo
/// would build a `ModuleScript`.
fn explicit_run_context(dir: &Path) -> Option<serde_json::Value> {
    let meta = MetaFile::load_from_file(&dir.join("meta.yaml")).ok()?;
    if !meta.class_name.eq_ignore_ascii_case("Script") {
        return None;
    }
    if crate::script_files::find_init_script(dir)
        .is_some_and(|(_, kind)| kind.run_context().is_some())
    {
        return None;
    }
    let value = meta.properties.get("RunContext")?;
    let text = match value {
        serde_yaml::Value::String(text) => text.clone(),
        other => serde_yaml::to_string(other).ok()?.trim().to_string(),
    };
    (!text.is_empty()).then(|| serde_json::Value::String(text))
}

fn ensure_containers<'a>(
    tree: &'a mut Map<String, Value>,
    segments: &[String],
) -> &'a mut Map<String, Value> {
    if segments.is_empty() {
        return tree;
    }

    let head = segments[0].clone();
    let entry = tree
        .entry(head.clone())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    let child = entry.as_object_mut().expect("just ensured an object");

    // The first segment under `tree` is a service: `ReplicatedStorage` is both
    // its key and its class. Deeper segments are plain containers.
    if !child.contains_key("$className") {
        child.insert("$className".to_string(), Value::String(head));
    }
    if segments.len() == 1 {
        return child;
    }

    // `ensure_containers` only writes `$className` for the segment it creates at
    // the root of the subtree it was given, so deeper nodes must not get one.
    ensure_containers_without_class(child, &segments[1..])
}

fn ensure_containers_without_class<'a>(
    node: &'a mut Map<String, Value>,
    segments: &[String],
) -> &'a mut Map<String, Value> {
    if segments.is_empty() {
        return node;
    }
    let head = segments[0].clone();
    let entry = node
        .entry(head)
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    let child = entry.as_object_mut().expect("just ensured an object");
    ensure_containers_without_class(child, &segments[1..])
}

fn sorted_child_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter(|path| !file_name(path).starts_with('.'))
        .collect();
    dirs.sort();
    dirs
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// `$path` is relative to the project (where `rovue.yaml` lives) and uses `/`.
fn relative_path_string(path: &Path, project_dir: &Path) -> String {
    let relative: PathBuf = path
        .strip_prefix(project_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| path.to_path_buf());
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str, config: &str, files: &[(&str, &str)]) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("rovue-export-rojo-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp project");
        fs::write(root.join("rovue.yaml"), config).expect("config");
        for (relative, contents) in files {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("parent");
            }
            fs::write(path, contents).expect("file");
        }
        root
    }

    fn export(project_dir: &Path, config_yaml: &str) -> Value {
        let config: RovueConfig = serde_yaml::from_str(config_yaml).expect("config parses");
        RojoProjectExporter::export(&config, project_dir)
            .expect("export")
            .project
    }

    #[test]
    fn the_tree_is_rooted_at_the_data_model() {
        let dir = project(
            "root",
            "name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );

        let project = export(
            &dir,
            "name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage\n",
        );

        assert_eq!(project["name"], "Demo");
        assert_eq!(project["tree"]["$className"], "DataModel");
        assert_eq!(project["tree"]["ReplicatedStorage"]["$path"], "src");
    }

    #[test]
    fn intermediate_target_segments_become_nested_containers() {
        let dir = project(
            "nested",
            "tree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );

        let project = export(
            &dir,
            "tree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
        );

        assert_eq!(
            project["tree"]["ReplicatedStorage"]["$className"],
            "ReplicatedStorage"
        );
        assert_eq!(
            project["tree"]["ReplicatedStorage"]["Shared"]["$path"],
            "src"
        );
    }

    #[test]
    fn a_target_of_game_mounts_every_child_directory() {
        let dir = project(
            "whole",
            "tree:\n  - src: .\n    target: game\n",
            &[
                ("Workspace/meta.yaml", "ClassName: Workspace\n"),
                (
                    "ServerScriptService/meta.yaml",
                    "ClassName: ServerScriptService\n",
                ),
            ],
        );

        let project = export(&dir, "tree:\n  - src: .\n    target: game\n");

        assert_eq!(project["tree"]["Workspace"]["$path"], "Workspace");
        assert_eq!(
            project["tree"]["ServerScriptService"]["$path"],
            "ServerScriptService"
        );
    }

    #[test]
    fn a_class_rojo_would_not_infer_is_written_out() {
        let dir = project(
            "class",
            "tree:\n  - src: src\n    target: game.ReplicatedStorage\n",
            &[("src/meta.yaml", "ClassName: Configuration\n")],
        );

        let project = export(
            &dir,
            "tree:\n  - src: src\n    target: game.ReplicatedStorage\n",
        );

        assert_eq!(
            project["tree"]["ReplicatedStorage"]["$className"],
            "Configuration"
        );
    }

    #[test]
    fn an_inferred_class_is_not_written_twice() {
        let dir = project(
            "inferred",
            "tree:\n  - src: src\n    target: game.ReplicatedStorage\n",
            &[
                ("src/meta.yaml", "ClassName: ModuleScript\n"),
                ("src/init.luau", "return {}\n"),
            ],
        );

        let project = export(
            &dir,
            "tree:\n  - src: src\n    target: game.ReplicatedStorage\n",
        );

        assert!(project["tree"]["ReplicatedStorage"]
            .get("$className")
            .is_none());
    }

    #[test]
    fn a_project_without_a_tree_mirrors_the_root_directory() {
        let dir = project(
            "mirror",
            "name: Demo\n",
            &[
                (
                    "src/ReplicatedStorage/meta.yaml",
                    "ClassName: ReplicatedStorage\n",
                ),
                (
                    "src/ServerScriptService/meta.yaml",
                    "ClassName: ServerScriptService\n",
                ),
            ],
        );

        let project = export(&dir, "name: Demo\n");

        assert_eq!(
            project["tree"]["ReplicatedStorage"]["$path"],
            "src/ReplicatedStorage"
        );
        assert_eq!(
            project["tree"]["ServerScriptService"]["$path"],
            "src/ServerScriptService"
        );
    }

    #[test]
    fn the_place_id_becomes_serve_place_ids() {
        let dir = project("place", "name: Demo\nplace_id: 1234\ntree: []\n", &[]);

        let project = export(&dir, "name: Demo\nplace_id: 1234\ntree: []\n");

        assert_eq!(project["servePlaceIds"][0], 1234);
    }

    #[test]
    fn two_rules_on_the_same_mount_warn_instead_of_overwriting() {
        let dir = project(
            "conflict",
            "tree:\n  - src: a\n    target: game.ReplicatedStorage.Shared\n  - src: b\n    target: game.ReplicatedStorage.Shared\n",
            &[
                ("a/meta.yaml", "ClassName: Folder\n"),
                ("b/meta.yaml", "ClassName: Folder\n"),
            ],
        );

        let config: RovueConfig = serde_yaml::from_str(
            "tree:\n  - src: a\n    target: game.ReplicatedStorage.Shared\n  - src: b\n    target: game.ReplicatedStorage.Shared\n",
        )
        .expect("config");
        let export = RojoProjectExporter::export(&config, &dir).expect("export");

        assert_eq!(export.warnings.len(), 1);
        assert_eq!(
            export.project["tree"]["ReplicatedStorage"]["Shared"]["$path"],
            "a"
        );
    }

    #[test]
    fn a_plugin_script_file_needs_no_class_or_run_context() {
        let dir = project(
            "plugin-file",
            "tree:\n  - src: src\n    target: game.ServerScriptService\n",
            &[("src/init.plugin.luau", "return nil\n")],
        );

        let project = export(
            &dir,
            "tree:\n  - src: src\n    target: game.ServerScriptService\n",
        );

        // Rojo infers `Script` + `RunContext = Plugin` from the file name, so
        // the mount must not add anything on top.
        let mount = &project["tree"]["ServerScriptService"];
        assert!(mount.get("$className").is_none(), "{mount}");
        assert!(mount.get("$properties").is_none(), "{mount}");
    }

    #[test]
    fn a_plugin_script_stored_as_init_luau_says_so_with_properties() {
        let dir = project(
            "plugin-meta",
            "tree:\n  - src: src\n    target: game.ServerScriptService\n",
            &[
                ("src/init.luau", "return nil\n"),
                (
                    "src/meta.yaml",
                    "ClassName: Script\nProperties:\n  RunContext: Plugin\n",
                ),
            ],
        );

        let project = export(
            &dir,
            "tree:\n  - src: src\n    target: game.ServerScriptService\n",
        );

        // Without `$properties` Rojo would build a `ModuleScript`, and the
        // generated place would disagree with `rovue build`.
        let mount = &project["tree"]["ServerScriptService"];
        assert_eq!(mount["$className"], "Script");
        assert_eq!(mount["$properties"]["RunContext"], "Plugin");
    }

    #[test]
    fn every_mount_points_at_a_directory_that_exists() {
        // roblox-ts and `wally publish` resolve `$path` against the project
        // directory and fail on a missing mount. This is the closest local
        // check to "would those tools accept the projection?".
        let dir = project(
            "mounts",
            "name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n  - src: vendor\n    target: game.ReplicatedStorage.Vendor\n",
            &[
                ("src/meta.yaml", "ClassName: Folder\n"),
                ("vendor/meta.yaml", "ClassName: Folder\n"),
            ],
        );

        let config: RovueConfig = serde_yaml::from_str(
            "name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n  - src: vendor\n    target: game.ReplicatedStorage.Vendor\n",
        )
        .expect("config");
        let export = RojoProjectExporter::export(&config, &dir).expect("export");

        let mut mounts = Vec::new();
        collect_paths(&export.project["tree"], &mut mounts);
        assert_eq!(mounts.len(), 2);
        for mount in mounts {
            assert!(
                dir.join(&mount).is_dir(),
                "`$path` '{}' does not exist",
                mount
            );
        }
    }

    fn collect_paths(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(object) => {
                if let Some(path) = object.get("$path").and_then(Value::as_str) {
                    out.push(path.to_string());
                }
                for child in object.values() {
                    collect_paths(child, out);
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect_paths(item, out);
                }
            }
            _ => {}
        }
    }
}
