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
    json_mode: bool,
) -> Result<()> {
    let target_dir = path.unwrap_or_else(|| PathBuf::from("src"));

    if !target_dir.exists() {
        if json_mode {
            println!(
                "{}",
                json!({ "status": "error", "message": "Directory does not exist" })
            );
        } else {
            eprintln!("{} Directory does not exist", "Error:".red().bold());
        }
        return Ok(());
    }

    let mut items = Vec::new();

    if let Ok(entries) = fs::read_dir(&target_dir) {
        for entry in entries.filter_map(|e| e.ok()) {
            let p = entry.path();
            let filename = p.file_name().and_then(|s| s.to_str()).unwrap_or_default();

            if !all && filename.starts_with('.') {
                continue;
            }

            if p.is_dir() {
                let meta_path = p.join("meta.yaml");
                let init_path = p.join("init.luau");

                let class_name = if meta_path.exists() {
                    MetaFile::load_from_file(&meta_path)
                        .map(|m| m.class_name)
                        .unwrap_or_else(|_| "Folder".to_string())
                } else {
                    "Folder".to_string()
                };

                let child_count = fs::read_dir(&p)
                    .map(|r| r.filter_map(|e| e.ok()).filter(|e| e.path().is_dir()).count())
                    .unwrap_or(0);

                items.push(json!({
                    "name": filename,
                    "className": class_name,
                    "hasInitScript": init_path.exists(),
                    "childCount": child_count,
                    "path": p.display().to_string()
                }));
            }
        }
    }

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&items)?);
    } else {
        println!("{} Contents of {}", "📂".cyan(), target_dir.display());
        for item in &items {
            let name = item["name"].as_str().unwrap_or_default();
            let class_name = item["className"].as_str().unwrap_or_default();
            let has_script = item["hasInitScript"].as_bool().unwrap_or(false);
            let children = item["childCount"].as_u64().unwrap_or(0);

            if long {
                println!(
                    "  {:20} [{}] {} {}",
                    name.bold(),
                    class_name.cyan(),
                    if has_script { "(init.luau)".green() } else { "".normal() },
                    format!("({} children)", children).dimmed()
                );
            } else {
                println!("  {} [{}]", name.bold(), class_name.dimmed());
            }
        }
    }

    Ok(())
}
