use anyhow::Result;
use colored::Colorize;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(
    path: Option<PathBuf>,
    long: bool,
    all: bool,
    show_class: bool,
    json_mode: bool,
) -> Result<()> {
    let target_dir = path.unwrap_or_else(|| PathBuf::from("src"));

    if !target_dir.exists() {
        anyhow::bail!("Directory '{}' does not exist", target_dir.display());
    }

    let mut items = Vec::new();

    if let Ok(entries) = fs::read_dir(&target_dir) {
        for entry in entries.filter_map(|e| e.ok()) {
            let p = entry.path();
            let filename = p.file_name().and_then(|s| s.to_str()).unwrap_or_default();

            if !all
                && (filename.starts_with('.')
                    || filename == "meta.yaml"
                    || filename == "init.luau"
                    || filename == "init.lua"
                    || !p.is_dir())
            {
                continue;
            }

            let is_dir = p.is_dir();
            let meta_path = p.join("meta.yaml");
            let init_path = p.join("init.luau");
            let init_lua_path = p.join("init.lua");
            let has_init_script = init_path.exists() || init_lua_path.exists();

            // A packed folder is one instance whose class and children live in
            // the file; `meta.yaml` beside it would say "Folder" and lie.
            let model_tree = if is_dir {
                rovue_core::model_file::find_in_dir(&p)
                    .and_then(|(file, format)| {
                        rovue_core::model_file::PackedModel::read(&p, file, format).ok()
                    })
                    .map(|packed| rovue_core::model_file::PackedTreeNode::from_pack(&packed))
            } else {
                None
            };

            let (class_name, display_name, has_meta) = if let Some(tree) = &model_tree {
                (tree.class_name.clone(), filename.to_string(), true)
            } else if is_dir {
                if meta_path.exists() {
                    match MetaFile::load_from_file(&meta_path) {
                        Ok(meta) => (
                            meta.class_name,
                            meta.name.unwrap_or_else(|| filename.to_string()),
                            true,
                        ),
                        Err(_) => ("Folder".to_string(), filename.to_string(), true),
                    }
                } else {
                    ("Folder".to_string(), filename.to_string(), false)
                }
            } else if filename.ends_with(".luau") || filename.ends_with(".lua") {
                ("Script".to_string(), filename.to_string(), false)
            } else {
                ("File".to_string(), filename.to_string(), false)
            };

            let child_count = if let Some(tree) = &model_tree {
                tree.children.len()
            } else if is_dir {
                fs::read_dir(&p)
                    .map(|r| {
                        r.filter_map(|e| e.ok())
                            .filter(|e| e.path().is_dir())
                            .count()
                    })
                    .unwrap_or(0)
            } else {
                0
            };

            items.push(json!({
                "Name": filename,
                "DisplayName": display_name,
                "ClassName": class_name,
                "IsDir": is_dir,
                "IsModel": model_tree.is_some(),
                "HasInitScript": has_init_script,
                "HasMeta": has_meta,
                "ChildCount": child_count,
                "Path": p.display().to_string()
            }));
        }
    }

    items.sort_by(|a, b| {
        let name_a = a["Name"].as_str().unwrap_or("").to_lowercase();
        let name_b = b["Name"].as_str().unwrap_or("").to_lowercase();
        name_a.cmp(&name_b)
    });

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }

    if long {
        for item in &items {
            let name = item["Name"].as_str().unwrap_or_default();
            let class_name = item["ClassName"].as_str().unwrap_or_default();
            let is_dir = item["IsDir"].as_bool().unwrap_or(false);
            let has_script = item["HasInitScript"].as_bool().unwrap_or(false);
            let children = item["ChildCount"].as_u64().unwrap_or(0);
            let is_model = item["IsModel"].as_bool().unwrap_or(false);

            let detail = if is_dir && is_model {
                format!("({} children, model)", children)
                    .dimmed()
                    .to_string()
            } else if is_dir {
                format!("({} children)", children).dimmed().to_string()
            } else if has_script {
                "(init.luau)".green().to_string()
            } else {
                "".to_string()
            };

            if show_class {
                println!("{:25} [{}]  {}", name, class_name.dimmed(), detail);
            } else {
                println!("{:25} {}", name, detail);
            }
        }
    } else {
        let mut formatted_names = Vec::new();
        for item in &items {
            let name = item["Name"].as_str().unwrap_or_default();
            let class_name = item["ClassName"].as_str().unwrap_or_default();

            if show_class {
                formatted_names.push(format!("{} [{}]", name, class_name.dimmed()));
            } else {
                formatted_names.push(name.to_string());
            }
        }

        println!("{}", formatted_names.join(" "));
    }

    Ok(())
}
