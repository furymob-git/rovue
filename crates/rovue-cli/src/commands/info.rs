use anyhow::Result;
use rovue_core::config::{RovueConfig, TreeRule};
use rovue_core::yaml::MetaFile;
use serde_json::{json, Value};
use std::path::Path;

/// The stable project description editor integrations need.
///
/// Everything here is resolved from `rovue.yaml` and the filesystem; no
/// protocol state is involved. Keeping it in one response avoids a YAML
/// parser (and a second source of truth) in every editor client.
pub fn project_json(project_dir: &Path) -> Result<Value> {
    let resolved = std::path::absolute(project_dir).unwrap_or_else(|_| project_dir.to_path_buf());
    let project_dir = resolved.as_path();
    let config = RovueConfig::load_from_dir(project_dir)?;
    let name = config.project_name(project_dir);

    // `tree:` is optional. Without it the whole root directory is mirrored,
    // so expose that as a single synthetic rule instead of listing every
    // default service.
    let rules = if config.tree.is_some() {
        config.effective_tree_rules()
    } else {
        vec![TreeRule::mapped(config.root.clone(), "game")]
    };

    let roots = rules
        .iter()
        .map(|rule| {
            let path = project_dir.join(&rule.src);
            let meta_path = path.join("meta.yaml");
            let has_meta = meta_path.is_file();
            let (display_name, class_name) = if has_meta {
                match MetaFile::load_from_file(&meta_path) {
                    Ok(meta) => (
                        meta.name.unwrap_or_else(|| folder_name(&path)),
                        meta.class_name,
                    ),
                    Err(_) => (folder_name(&path), "Folder".to_string()),
                }
            } else {
                (
                    rule.name.clone().unwrap_or_else(|| folder_name(&path)),
                    "Folder".to_string(),
                )
            };
            let has_init_script =
                path.join("init.luau").is_file() || path.join("init.lua").is_file();

            json!({
                "name": rule.name.clone().unwrap_or_else(|| display_name.clone()),
                "storageName": folder_name(&path),
                "src": rule.src.display().to_string(),
                "path": path.display().to_string(),
                "target": rule.target.clone(),
                "displayName": display_name,
                "className": class_name,
                "hasMeta": has_meta,
                "hasInitScript": has_init_script,
            })
        })
        .collect::<Vec<_>>();

    Ok(json!({
        "dir": project_dir.display().to_string(),
        "name": name,
        "root": config.root.display().to_string(),
        "port": config.port,
        "mode": config.mode.to_string(),
        "priority": serde_json::to_value(config.priority).unwrap_or(Value::Null),
        "roots": roots,
    }))
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "Rovue".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn project(name: &str, config: &str, files: &[(&str, &str)]) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("rovue-info-test-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("rovue.yaml"), config).unwrap();
        for (relative, contents) in files {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, contents).unwrap();
        }
        root
    }

    #[test]
    fn explicit_tree_and_duplicate_names_are_reported() {
        let root = project(
            "duplicates",
            "name: Demo\nroot: src\ntree:\n  - name: Map\n    src: src/Map\n    target: game.Workspace.Map\n",
            &[
                ("src/Map/meta.yaml", "ClassName: Folder\n"),
                (
                    "src/Map/Tower-1/meta.yaml",
                    "ClassName: Folder\nName: Tower\n",
                ),
                (
                    "src/Map/Tower-2/meta.yaml",
                    "ClassName: Folder\nName: Tower\n",
                ),
            ],
        );

        let value = project_json(&root).expect("project JSON");
        assert_eq!(value["name"], "Demo");
        assert_eq!(value["mode"], "bidirectional");
        assert_eq!(value["priority"], "ask");
        assert_eq!(value["roots"][0]["displayName"], "Map");
        assert_eq!(value["roots"][0]["storageName"], "Map");
        assert_eq!(value["roots"][0]["target"], "game.Workspace.Map");
        assert_eq!(value["roots"][0]["name"], "Map");
        assert!(value["roots"][0]["hasMeta"].as_bool().unwrap());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_config_without_tree_has_one_root() {
        let root = project(
            "implicit",
            "name: Demo\nroot: src\n",
            &[("src/meta.yaml", "ClassName: Folder\n")],
        );

        let value = project_json(&root).expect("project JSON");
        assert_eq!(value["roots"].as_array().unwrap().len(), 1);
        assert_eq!(value["roots"][0]["src"], "src");
        assert_eq!(value["roots"][0]["target"], "game");

        let _ = fs::remove_dir_all(&root);
    }
}
