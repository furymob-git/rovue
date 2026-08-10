use anyhow::Result;
use colored::Colorize;
use rovue_core::yaml::MetaFile;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub fn execute(
    path: Option<PathBuf>,
    depth: Option<usize>,
    show_class: bool,
    json_mode: bool,
) -> Result<()> {
    let target_dir = path.unwrap_or_else(|| PathBuf::from("src"));

    if !target_dir.exists() {
        if json_mode {
            println!(
                "{}",
                json!({ "status": "error", "message": "Target tree path does not exist" })
            );
        } else {
            eprintln!("{} Target tree path does not exist", "Error:".red().bold());
        }
        return Ok(());
    }

    let tree_json = build_tree_node(&target_dir, 0, depth.unwrap_or(usize::MAX))?;

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&tree_json)?);
    } else {
        println!("{}", target_dir.display().to_string().bold());
        render_tree_ascii(&tree_json, "", show_class);
    }

    Ok(())
}

fn build_tree_node(dir_path: &Path, current_depth: usize, max_depth: usize) -> Result<Value> {
    let name = dir_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Root".to_string());

    let meta_path = dir_path.join("meta.yaml");
    let class_name = if meta_path.exists() {
        MetaFile::load_from_file(&meta_path)
            .map(|m| m.class_name)
            .unwrap_or_else(|_| "Folder".to_string())
    } else {
        "Folder".to_string()
    };

    let mut children = Vec::new();

    if current_depth < max_depth {
        if let Ok(entries) = fs::read_dir(dir_path) {
            let mut dirs: Vec<_> = entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();

            for child_path in dirs {
                let child_val = build_tree_node(&child_path, current_depth + 1, max_depth)?;
                children.push(child_val);
            }
        }
    }

    Ok(json!({
        "Name": name,
        "ClassName": class_name,
        "Children": children
    }))
}

fn render_tree_ascii(node: &Value, prefix: &str, show_class: bool) {
    if let Some(children) = node["Children"].as_array() {
        let count = children.len();
        for (i, child) in children.iter().enumerate() {
            let is_last = i == count - 1;
            let connector = if is_last { "└── " } else { "├── " };
            let child_name = child["Name"].as_str().unwrap_or_default();
            let class_name = child["ClassName"].as_str().unwrap_or_default();

            if show_class {
                println!(
                    "{}{}{} [{}]",
                    prefix,
                    connector,
                    child_name.cyan(),
                    class_name.dimmed()
                );
            } else {
                println!("{}{}{}", prefix, connector, child_name);
            }

            let next_prefix = format!("{}{}", prefix, if is_last { "    " } else { "│   " });
            render_tree_ascii(child, &next_prefix, show_class);
        }
    }
}
